//! The command line, `kestrike-reconciler <command> --config <file>`, `kestrike-reconciler marks <file>` or
//! `kestrike-reconciler format-set`, and the process's exit codes.

use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use kestrike::failover::records::Host;

use crate::check::{Prior, Words};

/// `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, `verdict` read
/// the zone's volumes complete, whatever the verdicts it printed, or `format-set` printed the set its build
/// declares.
/// `init`, `verdict`, `check` and `install` return [`EXIT_OK`] only if the report write succeeds ([`reported`]).
pub const EXIT_OK: u8 = 0;
/// The store table failed to open, the signal handlers failed to install, the boot clock failed to read (`run`,
/// and `verdict` ahead of its one read), or the status writer's draw from the operating system's entropy failed. A
/// boot clock that fails to read at the end of the withdrawing tick exits [`EXIT_WITHDRAWN`].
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

pub const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       kestrike-reconciler run --config <file>\n       kestrike-reconciler verdict --config <file>\n       kestrike-reconciler marks <file>\n       kestrike-reconciler check --config <file> --candidate <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--uncompared]\n       kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock <file> --directory <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--uncompared]\n       kestrike-reconciler format-set\n";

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
    /// startup is done it ends [`EXIT_OK`] or [`EXIT_CONFIG`]; a startup that cannot set the core limit or the
    /// file size signal's action writes that step's line to standard error ahead of the word and ends
    /// [`EXIT_OPEN`] once that write returns, as for every command.
    FormatSet,
}

fn digest(text: &str) -> Option<String> {
    crate::file::key(text).map(|_| text.to_owned())
}

/// The optional words of `check` and `install`, which stand behind the fixed ones in any order.
///
/// # Errors
///
/// The count of the leading words of `args` that fit. The word behind them is the first that does not: a
/// word that opens no optional word, a word that stands a second time, `--uncompared` beside `--prior` or
/// `--prior-sha256`, or a value that its word does not take. The count is the length of `args` where the
/// words end ahead of a value, or hold one of `--prior` and `--prior-sha256` without the other.
fn words(args: &[String]) -> Result<Words, usize> {
    let mut words = Words::default();
    let (mut prior, mut sha256) = (None, None);
    let mut fit = 0;
    while let Some(flag) = args.get(fit) {
        let value = args.get(fit + 1).ok_or(args.len());
        let unpaired = prior.is_none() && sha256.is_none();
        match flag.as_str() {
            "--prior" if prior.is_none() && !words.uncompared => {
                prior = Some(PathBuf::from(value?));
            }
            "--prior-sha256" if sha256.is_none() && !words.uncompared => {
                sha256 = Some(digest(value?).ok_or(fit + 1)?);
            }
            "--retire" => {
                let host = value?;
                let digits = !host.is_empty() && host.bytes().all(|digit| digit.is_ascii_digit());
                let host = digits.then(|| host.parse().ok().and_then(Host::new));
                let host = host.flatten().ok_or(fit + 1)?;
                if words.retire.contains(&host) {
                    return Err(fit + 1);
                }
                words.retire.push(host);
            }
            "--uncompared" if !words.uncompared && unpaired => {
                words.uncompared = true;
                fit += 1;
                continue;
            }
            _ => return Err(fit),
        }
        fit += 2;
    }
    words.prior = match (prior, sha256) {
        (Some(path), Some(sha256)) => Some(Prior { path, sha256 }),
        (None, None) => None,
        _ => return Err(fit),
    };
    Ok(words)
}

const WORDS: &str = "optional `--prior <file> --prior-sha256 <digest>`, `--retire <host>` for each host the edit \
                     retires, and `--uncompared`, which excludes `--prior`";

/// The count of the leading words of `args` that fit `flags`, each of which stands ahead of its value, in that
/// order: twice the count of `flags` where each stands with a value.
fn fixed(args: &[String], flags: &[&str]) -> usize {
    let mut fit = 0;
    for (flag, pair) in flags.iter().zip(args.chunks(2)) {
        match pair {
            [word, _] if word == flag => fit += 2,
            [word] if word == flag => return fit + 1,
            _ => return fit,
        }
    }
    fit
}

/// The clause that ends the `expected` line of `command`: the place of the first of the `len` words behind
/// `command` that leaves the form, of which `fit` leading words fit it, or that the words end ahead of the
/// form's end. The clause counts words and quotes none.
fn left(command: &str, fit: usize, len: usize) -> String {
    if fit < len {
        let place = fit + 1;
        format!("; word {place} behind `{command}` is the first that leaves that form")
    } else {
        format!("; the words behind `{command}` end where that form requires another")
    }
}

fn check(args: &[String]) -> Result<Command, String> {
    let refused = |fit| {
        let left = left("check", fit, args.len());
        format!("expected `--config <file> --candidate <file>` and then {WORDS} after check{left}")
    };
    let fit = fixed(args, &["--config", "--candidate"]);
    let ([_, config, _, candidate, rest @ ..], 4) = (args, fit) else {
        return Err(refused(fit));
    };
    let words = words(rest).map_err(|optional| refused(fit + optional))?;
    Ok(Command::Check {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        words,
    })
}

fn install(args: &[String]) -> Result<Command, String> {
    let refused = |fit| {
        let left = left("install", fit, args.len());
        format!(
            "expected `--config <file> --candidate <file> --sha256 <digest> --lock <file> --directory <file>`, each \
             digest as 64 lowercase hexadecimal digits, and then {WORDS} after install{left}"
        )
    };
    let flags = [
        "--config",
        "--candidate",
        "--sha256",
        "--lock",
        "--directory",
    ];
    let sha256 = args.get(5).and_then(|text| digest(text));
    // The digest is word 6: where it is no digest, no later word is the first that leaves the form.
    let fit = match fixed(args, &flags) {
        fit if fit > 5 && sha256.is_none() => 5,
        fit => fit,
    };
    let (
        [
            _,
            config,
            _,
            candidate,
            _,
            _,
            _,
            lock,
            _,
            directory,
            rest @ ..,
        ],
        Some(sha256),
        10,
    ) = (args, sha256, fit)
    else {
        return Err(refused(fit));
    };
    let words = words(rest).map_err(|optional| refused(fit + optional))?;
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
/// `parse` names unknown commands and reports that `--help` and `-h` must appear alone and that `format-set` takes
/// no argument. For empty input or malformed `init`, `run`, or `verdict` arguments, it reports the expected
/// `--config <file>`. It forwards errors from `check`.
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
        "format-set" => {
            return match &args[1..] {
                [] => Ok(Command::FormatSet),
                _ => Err("`format-set` takes no argument".to_owned()),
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
