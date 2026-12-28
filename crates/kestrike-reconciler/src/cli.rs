//! The command line, `kestrike-reconciler <command> --config <file>`, and the process's exit codes.

use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use kestrike::failover::records::Host;

use crate::check::{Prior, Words};

/// `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, or `verdict` read
/// the zone's volumes complete, whatever the verdicts it printed.
/// `init`, `verdict`, `check` and `install` return [`EXIT_OK`] only if the report write succeeds ([`reported`]).
pub const EXIT_OK: u8 = 0;
/// The store table failed to open, the signal handlers failed to install, the boot clock failed to read (`run`,
/// and `verdict` ahead of its one read), or the status writer's draw from the operating system's entropy failed. A
/// boot clock that fails to read at the end of the withdrawing tick exits [`EXIT_WITHDRAWN`].
/// On report write failure, [`reported`] maps [`EXIT_OK`] to [`EXIT_OPEN`].
pub const EXIT_OPEN: u8 = 1;
/// The command line, the configuration or a file it names failed a check.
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

pub const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       kestrike-reconciler run --config <file>\n       kestrike-reconciler verdict --config <file>\n       kestrike-reconciler marks <file>\n       kestrike-reconciler check --config <file> --candidate <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--uncompared]\n       kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock <file> --directory <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--uncompared]\n";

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
}

fn digest(text: &str) -> Option<String> {
    crate::file::key(text).map(|_| text.to_owned())
}

/// The optional words of `check` and `install`, which stand behind the command's own words in any order.
///
/// # Errors
///
/// The first slip, as a sentence that opens with `expected` and names the option at fault and the form it
/// takes. The sentence holds no word of the command line: a value is named by its option alone.
fn words(mut args: &[String]) -> Result<Words, &'static str> {
    let mut words = Words::default();
    let (mut prior, mut sha256) = (None, None);
    loop {
        args = match args {
            [] => break,
            [flag, ..] if flag == "--prior" && prior.is_some() => {
                return Err("expected `--prior <file>` at most once");
            }
            [flag, path, rest @ ..] if flag == "--prior" => {
                prior = Some(PathBuf::from(path));
                rest
            }
            [flag] if flag == "--prior" => return Err("expected a file behind `--prior`"),
            [flag, ..] if flag == "--prior-sha256" && sha256.is_some() => {
                return Err("expected `--prior-sha256 <digest>` at most once");
            }
            [flag, text, rest @ ..] if flag == "--prior-sha256" => {
                sha256 =
                    Some(digest(text).ok_or(
                        "expected 64 lowercase hexadecimal digits behind `--prior-sha256`",
                    )?);
                rest
            }
            [flag] if flag == "--prior-sha256" => {
                return Err("expected a digest behind `--prior-sha256`");
            }
            [flag, host, rest @ ..] if flag == "--retire" => {
                let digits = !host.is_empty() && host.bytes().all(|digit| digit.is_ascii_digit());
                let host = digits.then(|| host.parse().ok().and_then(Host::new));
                let host = host.flatten().ok_or(
                    "expected a host's number, decimal digits alone from 1 to 18446744073709551615, \
                     behind `--retire`",
                )?;
                if words.retire.contains(&host) {
                    return Err("expected each host of `--retire <host>` once");
                }
                words.retire.push(host);
                rest
            }
            [flag] if flag == "--retire" => return Err("expected a host behind `--retire`"),
            [flag, ..] if flag == "--uncompared" && words.uncompared => {
                return Err("expected `--uncompared` at most once");
            }
            [flag, rest @ ..] if flag == "--uncompared" => {
                words.uncompared = true;
                rest
            }
            _ => {
                return Err(
                    "expected `--prior`, `--prior-sha256`, `--retire` or `--uncompared` where another \
                     word stands",
                );
            }
        };
    }
    words.prior = match (prior, sha256) {
        (Some(_), Some(_)) if words.uncompared => {
            return Err("expected no `--prior` beside `--uncompared`");
        }
        (Some(path), Some(sha256)) => Some(Prior { path, sha256 }),
        (None, None) => None,
        _ => return Err("expected `--prior <file>` and `--prior-sha256 <digest>` together"),
    };
    Ok(words)
}

fn check(args: &[String]) -> Result<Command, String> {
    let [flag, config, second, candidate, rest @ ..] = args else {
        return Err(CHECK_HEAD.to_owned());
    };
    if flag != "--config" || second != "--candidate" {
        return Err(CHECK_HEAD.to_owned());
    }
    let words = words(rest).map_err(|slip| format!("{slip} after check"))?;
    Ok(Command::Check {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        words,
    })
}

/// The refusal of a `check` whose first four words are not its own two options, each with its value.
const CHECK_HEAD: &str =
    "expected `--config <file> --candidate <file>` as the first words, in that order, after check";

/// The refusal of an `install` whose first ten words are not its own five options, each with its value.
const INSTALL_HEAD: &str = "expected `--config <file> --candidate <file> --sha256 <digest> --lock <file> \
                            --directory <file>` as the first words, in that order, after install";

fn install(args: &[String]) -> Result<Command, String> {
    let [
        flag,
        config,
        second,
        candidate,
        third,
        sha256,
        fourth,
        lock,
        fifth,
        directory,
        rest @ ..,
    ] = args
    else {
        return Err(INSTALL_HEAD.to_owned());
    };
    let named = flag == "--config"
        && second == "--candidate"
        && third == "--sha256"
        && fourth == "--lock"
        && fifth == "--directory";
    if !named {
        return Err(INSTALL_HEAD.to_owned());
    }
    let sha256 = digest(sha256)
        .ok_or("expected 64 lowercase hexadecimal digits behind `--sha256` after install")?;
    let words = words(rest).map_err(|slip| format!("{slip} after install"))?;
    Ok(Command::Install {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        sha256,
        lock: PathBuf::from(lock),
        directory: PathBuf::from(directory),
        words,
    })
}

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// `parse` names unknown commands and reports that `--help` and `-h` must appear alone. For empty input or
/// malformed `init`, `run`, or `verdict` arguments, it reports the expected `--config <file>`. It forwards the
/// errors of `check` and of `install`, each of which names the option at the first slip and holds no value
/// of the command line.
/// If any argument contains a control character, `parse` returns the fixed error
/// `an argument holds a control character`.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if args.iter().any(|arg| arg.chars().any(char::is_control)) {
        return Err("an argument holds a control character".to_owned());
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
