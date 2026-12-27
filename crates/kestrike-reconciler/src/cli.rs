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

/// The values of `flags`, the words that open a command's arguments in this one order, each with its value,
/// and the arguments behind them.
///
/// # Errors
///
/// The first place where `args` leave that form: the flag that is missing, the flag that stands with no
/// value, or the word that stands where the flag is expected. [`parse`] has refused every argument that
/// holds a control character, and the word is written in Rust's debug form.
fn leading<'a>(
    mut args: &'a [String],
    flags: &[&str],
) -> Result<(Vec<&'a String>, &'a [String]), String> {
    let mut values = Vec::with_capacity(flags.len());
    for flag in flags {
        args = match args {
            [word, value, rest @ ..] if word == flag => {
                values.push(value);
                rest
            }
            [word] if word == flag => return Err(format!("`{flag}` stands with no value")),
            [word, ..] => return Err(format!("{word:?} stands where `{flag}` is expected")),
            [] => return Err(format!("`{flag}` is missing")),
        };
    }
    Ok((values, args))
}

/// The optional words of `check` and `install`, in any order and each at most once but `--retire`, which
/// stands once for each host.
///
/// # Errors
///
/// The first word that leaves the form, by its name: a word that stands with no value or a second time, a
/// digest or a host outside its form, a host retired twice, a word the two commands do not take, `--prior`
/// without `--prior-sha256` or the reverse, and `--uncompared` beside `--prior`.
fn words(mut args: &[String]) -> Result<Words, String> {
    let mut words = Words::default();
    let (mut prior, mut sha256) = (None, None);
    loop {
        args = match args {
            [] => break,
            [flag, path, rest @ ..] if flag == "--prior" && prior.is_none() => {
                prior = Some(PathBuf::from(path));
                rest
            }
            [flag, text, rest @ ..] if flag == "--prior-sha256" && sha256.is_none() => {
                let taken = digest(text);
                sha256 =
                    Some(taken.ok_or(
                        "`--prior-sha256` takes a digest of 64 lowercase hexadecimal digits",
                    )?);
                rest
            }
            [flag, host, rest @ ..] if flag == "--retire" => {
                let digits = !host.is_empty() && host.bytes().all(|digit| digit.is_ascii_digit());
                let number = digits.then(|| host.parse().ok().and_then(Host::new));
                let number = number.flatten().ok_or_else(|| {
                    format!("`--retire` takes a host's number above zero, and not {host:?}")
                })?;
                if words.retire.contains(&number) {
                    return Err(format!("`--retire {host}` stands twice"));
                }
                words.retire.push(number);
                rest
            }
            [flag, rest @ ..] if flag == "--uncompared" && !words.uncompared => {
                words.uncompared = true;
                rest
            }
            [flag] if ["--prior", "--prior-sha256", "--retire"].contains(&flag.as_str()) => {
                return Err(format!("`{flag}` stands with no value"));
            }
            [flag, ..]
                if ["--prior", "--prior-sha256", "--uncompared"].contains(&flag.as_str()) =>
            {
                return Err(format!("`{flag}` stands twice"));
            }
            [word, ..] => return Err(format!("{word:?} is no word of this command")),
        };
    }
    words.prior = match (prior, sha256) {
        (Some(path), Some(sha256)) if !words.uncompared => Some(Prior { path, sha256 }),
        (None, None) => None,
        (Some(_), Some(_)) => return Err("`--uncompared` excludes `--prior`".to_owned()),
        _ => {
            return Err("`--prior` and `--prior-sha256` stand together or not at all".to_owned());
        }
    };
    Ok(words)
}

const WORDS: &str = "optional `--prior <file> --prior-sha256 <digest>`, `--retire <host>` for each host the edit \
                     retires, and `--uncompared`, which excludes `--prior`";

/// `check` over `args`, the arguments behind the command.
///
/// # Errors
///
/// What leaves the form ([`leading`], [`words`]), and behind it the form.
fn check(args: &[String]) -> Result<Command, String> {
    let parsed = leading(args, &["--config", "--candidate"])
        .and_then(|(values, rest)| Ok((values, words(rest)?)));
    let (values, words) = parsed.map_err(|left| {
        format!(
            "{left}; expected `--config <file> --candidate <file>` and then {WORDS} after check"
        )
    })?;
    Ok(Command::Check {
        config: PathBuf::from(values[0]),
        candidate: PathBuf::from(values[1]),
        words,
    })
}

/// `install` over `args`, the arguments behind the command.
///
/// # Errors
///
/// What leaves the form ([`leading`], the digest's form, [`words`]), and behind it the form.
fn install(args: &[String]) -> Result<Command, String> {
    let flags = [
        "--config",
        "--candidate",
        "--sha256",
        "--lock",
        "--directory",
    ];
    let parsed = leading(args, &flags).and_then(|(values, rest)| {
        let sha256 = digest(values[2])
            .ok_or("`--sha256` takes a digest of 64 lowercase hexadecimal digits")?;
        Ok((values, sha256, words(rest)?))
    });
    let (values, sha256, words) = parsed.map_err(|left| {
        format!(
            "{left}; expected `--config <file> --candidate <file> --sha256 <digest> --lock <file> --directory \
             <file>`, each digest as 64 lowercase hexadecimal digits, and then {WORDS} after install"
        )
    })?;
    Ok(Command::Install {
        config: PathBuf::from(values[0]),
        candidate: PathBuf::from(values[1]),
        sha256,
        lock: PathBuf::from(values[3]),
        directory: PathBuf::from(values[4]),
        words,
    })
}

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// `parse` names unknown commands and reports that `--help` and `-h` must appear alone. For empty input it
/// reports the expected `--config <file>`. For malformed `init`, `run`, or `verdict` arguments it names what
/// leaves the form ([`leading`]), or the word behind the file, ahead of the expected `--config <file>`. It
/// forwards errors from `check` and `install`, which name what leaves their forms the same way.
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
    let named = leading(&args[1..], &["--config"]).and_then(|(values, rest)| match rest {
        [] => Ok(values[0]),
        [word, ..] => Err(format!(
            "{word:?} stands behind the file, where the command line ends"
        )),
    });
    match named {
        Ok(config) => Ok(make(PathBuf::from(config))),
        Err(left) => Err(format!(
            "{left}; expected `--config <file>` after the command"
        )),
    }
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
