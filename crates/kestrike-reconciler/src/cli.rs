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

const DIGEST: &str = "takes 64 lowercase hexadecimal digits";

/// The optional words behind the options a command opens with.
///
/// # Errors
///
/// The word that breaks the rule of the optional words, with what it breaks: a word that is none of them, one
/// that ends the line with no value, one given twice, a value outside its form, a `--prior` with no
/// `--prior-sha256` or the reverse, or `--uncompared` beside `--prior`.
fn words(mut args: &[String]) -> Result<Words, String> {
    let mut words = Words::default();
    let (mut prior, mut sha256) = (None, None);
    loop {
        args = match args {
            [] => break,
            [flag, rest @ ..] if flag == "--uncompared" => {
                if words.uncompared {
                    return Err(format!("`{flag}` is given twice"));
                }
                words.uncompared = true;
                rest
            }
            [flag, value, rest @ ..]
                if ["--prior", "--prior-sha256", "--retire"].contains(&flag.as_str()) =>
            {
                let twice = || format!("`{flag}` is given twice");
                match flag.as_str() {
                    "--prior" if prior.is_some() => return Err(twice()),
                    "--prior" => prior = Some(PathBuf::from(value)),
                    "--prior-sha256" if sha256.is_some() => return Err(twice()),
                    "--prior-sha256" => {
                        sha256 = Some(digest(value).ok_or(format!("`{flag}` {DIGEST}"))?);
                    }
                    _ => {
                        let digits =
                            !value.is_empty() && value.bytes().all(|digit| digit.is_ascii_digit());
                        let host = digits.then(|| value.parse().ok().and_then(Host::new));
                        let host = host.flatten().ok_or(format!(
                            "`{flag}` takes a host's number, decimal digits from 1 to 18446744073709551615"
                        ))?;
                        if words.retire.contains(&host) {
                            return Err(format!("`{flag} {value}` is given twice"));
                        }
                        words.retire.push(host);
                    }
                }
                rest
            }
            [flag] if ["--prior", "--prior-sha256", "--retire"].contains(&flag.as_str()) => {
                return Err(format!("`{flag}` has no value"));
            }
            [other, ..] => return Err(format!("`{other}` is none of the optional words")),
        };
    }
    words.prior = match (prior, sha256) {
        (Some(_), Some(_)) if words.uncompared => {
            return Err("`--uncompared` and `--prior` are given together".to_owned());
        }
        (Some(path), Some(sha256)) => Some(Prior { path, sha256 }),
        (None, None) => None,
        (Some(_), None) => return Err("`--prior` came with no `--prior-sha256`".to_owned()),
        (None, Some(_)) => return Err("`--prior-sha256` came with no `--prior`".to_owned()),
    };
    Ok(words)
}

/// The values of the options `names`, with which `args` opens in that order, and the words behind them.
///
/// # Errors
///
/// The first word that breaks the order: the option that is missing, the word that stands in an option's
/// place, or the option that ends the line with no value.
fn leading<'a, const N: usize>(
    names: [&str; N],
    mut args: &'a [String],
) -> Result<([&'a str; N], &'a [String]), String> {
    let mut values = [""; N];
    for (value, name) in values.iter_mut().zip(names) {
        args = match args {
            [flag, text, rest @ ..] if flag == name => {
                *value = text.as_str();
                rest
            }
            [flag] if flag == name => return Err(format!("`{name}` has no value")),
            [] => return Err(format!("`{name}` is missing")),
            [other, ..] => return Err(format!("`{other}` stands where `{name}` is expected")),
        };
    }
    Ok((values, args))
}

const WORDS: &str = "optional `--prior <file> --prior-sha256 <digest>`, `--retire <host>` for each host the edit \
                     retires, and `--uncompared`, which excludes `--prior`";

fn check(args: &[String]) -> Result<Command, String> {
    let parsed = leading(["--config", "--candidate"], args)
        .and_then(|(values, rest)| words(rest).map(|words| (values, words)));
    let ([config, candidate], words) = parsed.map_err(|cause| {
        format!(
            "{cause}; expected `--config <file> --candidate <file>` and then {WORDS} after check"
        )
    })?;
    Ok(Command::Check {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        words,
    })
}

fn install(args: &[String]) -> Result<Command, String> {
    let names = [
        "--config",
        "--candidate",
        "--sha256",
        "--lock",
        "--directory",
    ];
    let parsed = leading(names, args).and_then(|(values, rest)| {
        let sha256 = digest(values[2]).ok_or(format!("`--sha256` {DIGEST}"))?;
        words(rest).map(|words| (values, sha256, words))
    });
    let ([config, candidate, _, lock, directory], sha256, words) = parsed.map_err(|cause| {
        format!(
            "{cause}; expected `--config <file> --candidate <file> --sha256 <digest> --lock <file> --directory \
             <file>`, each digest as 64 lowercase hexadecimal digits, and then {WORDS} after install"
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

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// `parse` names unknown commands and reports that `--help` and `-h` must appear alone. A line with no word says
/// that no command is given. For `init`, `run`, `verdict`, `check` and `install` it names the first word that
/// breaks the command line and what it breaks, ahead of the words the command expects.
/// If any argument contains a control character, `parse` returns the fixed error
/// `an argument holds a control character`.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if args.iter().any(|arg| arg.chars().any(char::is_control)) {
        return Err("an argument holds a control character".to_owned());
    }
    let Some(command) = args.first() else {
        return Err("no command is given".to_owned());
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
    let cause = match leading(["--config"], &args[1..]) {
        Ok(([config], [])) => return Ok(make(PathBuf::from(config))),
        Ok((_, [word, ..])) => {
            format!("`{word}` stands behind `--config <file>`, where the line ends")
        }
        Err(cause) => cause,
    };
    Err(format!(
        "{cause}; expected `--config <file>` after {command}"
    ))
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
