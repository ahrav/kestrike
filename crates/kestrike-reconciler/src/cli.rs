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

/// The words `check` and `install` take behind their leading options, in any order, or the first departure
/// among them: a word that is none of the four, an option with no value behind it, a value of another form
/// than its option takes, a word or a retired host given twice, or a `--prior` that stands without its digest,
/// without its file or beside `--uncompared`. A departure names its option and quotes no value.
fn words(mut args: &[String]) -> Result<Words, String> {
    let mut words = Words::default();
    let (mut prior, mut sha256) = (None, None);
    while let [flag, rest @ ..] = args {
        let (name, valued) = match flag.as_str() {
            "--uncompared" => ("--uncompared", false),
            "--prior" => ("--prior", true),
            "--prior-sha256" => ("--prior-sha256", true),
            "--retire" => ("--retire", true),
            other => return Err(format!("{other:?} is no word of the command")),
        };
        let value = match rest {
            [value, ..] if valued => value.as_str(),
            [] if valued => return Err(format!("`{name}` has no value")),
            _ => "",
        };
        let held = match name {
            "--uncompared" => std::mem::replace(&mut words.uncompared, true),
            "--prior" => prior.replace(PathBuf::from(value)).is_some(),
            "--prior-sha256" => {
                let digest = digest(value)
                    .ok_or("`--prior-sha256` takes 64 lowercase hexadecimal digits")?;
                sha256.replace(digest).is_some()
            }
            _ => {
                let digits = !value.is_empty() && value.bytes().all(|digit| digit.is_ascii_digit());
                let host = digits.then(|| value.parse().ok().and_then(Host::new));
                let host = host
                    .flatten()
                    .ok_or("`--retire` takes a host's number in decimal digits, 1 or more")?;
                if words.retire.contains(&host) {
                    return Err("`--retire` names one host twice".to_owned());
                }
                words.retire.push(host);
                false
            }
        };
        if held {
            return Err(format!("`{name}` is given twice"));
        }
        args = &rest[usize::from(valued)..];
    }
    words.prior = match (prior, sha256) {
        (Some(_), Some(_)) if words.uncompared => {
            return Err("`--uncompared` excludes `--prior`".to_owned());
        }
        (Some(path), Some(sha256)) => Some(Prior { path, sha256 }),
        (None, None) => None,
        (Some(_), None) => return Err("`--prior` stands without `--prior-sha256`".to_owned()),
        (None, Some(_)) => return Err("`--prior-sha256` stands without `--prior`".to_owned()),
    };
    Ok(words)
}

/// The values of `names`, the options a command takes first, each with its value and in this order, and the
/// words behind them; or the first departure: the option that is missing, that has no value, or in whose
/// place another word stands.
fn leading<'a, const N: usize>(
    names: [&str; N],
    mut args: &'a [String],
) -> Result<([&'a str; N], &'a [String]), String> {
    let mut values = [""; N];
    for (name, value) in names.into_iter().zip(&mut values) {
        args = match args {
            [flag, given, rest @ ..] if flag == name => {
                *value = given.as_str();
                rest
            }
            [flag] if flag == name => return Err(format!("`{name}` has no value")),
            [other, ..] => return Err(format!("{other:?} stands where `{name}` is expected")),
            [] => return Err(format!("`{name}` is missing")),
        };
    }
    Ok((values, args))
}

const WORDS: &str = "optional `--prior <file> --prior-sha256 <digest>`, `--retire <host>` for each host the edit \
                     retires, and `--uncompared`, which excludes `--prior`";

fn check(args: &[String]) -> Result<Command, String> {
    let parsed = leading(["--config", "--candidate"], args)
        .and_then(|(values, rest)| Ok((values, words(rest)?)));
    let ([config, candidate], words) = parsed.map_err(|departure| {
        format!("{departure}: expected `--config <file> --candidate <file>` and then {WORDS} after check")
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
        let sha256 = digest(values[2]).ok_or("`--sha256` takes 64 lowercase hexadecimal digits")?;
        Ok((values, sha256, words(rest)?))
    });
    let ([config, candidate, _, lock, directory], sha256, words) = parsed.map_err(|departure| {
        format!(
            "{departure}: expected `--config <file> --candidate <file> --sha256 <digest> --lock <file> \
             --directory <file>`, each digest as 64 lowercase hexadecimal digits, and then {WORDS} after install"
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
/// `parse` names unknown commands and reports that `--help` and `-h` must appear alone. For empty input or
/// malformed `init`, `run`, or `verdict` arguments, it reports the expected `--config <file>`. It forwards the
/// errors of `check` and `install`, each of which opens with the command line's first departure from the
/// command's form.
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
