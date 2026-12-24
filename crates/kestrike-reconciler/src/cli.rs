//! The command line, `kestrike-reconciler <command> --config <file>`, and the process's exit codes.

use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use kestrike::failover::records::Host;

use crate::check::Words;

/// `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, or `verdict` read
/// the zone's volumes complete, whatever the verdicts it printed.
pub const EXIT_OK: u8 = 0;
/// The store table failed to open, the signal handlers failed to install, the boot clock failed to read (`run`,
/// and `verdict` ahead of its one read), or the status writer's draw from the operating system's entropy failed. A
/// boot clock that fails to read at the end of the withdrawing tick exits [`EXIT_WITHDRAWN`].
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
pub const EXIT_DEVICE: u8 = 8;
pub const EXIT_UNPLACED: u8 = 9;
pub const EXIT_UNSYNCED: u8 = 10;

pub const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       kestrike-reconciler run --config <file>\n       kestrike-reconciler verdict --config <file>\n       kestrike-reconciler check --config <file> --candidate <file> [--prior <file>] [--retire <host>]... [--uncompared]\n       kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock <file> [--prior <file>] [--retire <host>]... [--uncompared]\n";

/// `report` ignores stderr write errors so the caller retains control of the exit code.
pub fn report(message: fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr(), "kestrike-reconciler: {message}");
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
        words: Words,
    },
}

fn words(mut args: &[String]) -> Option<Words> {
    let mut words = Words::default();
    loop {
        args = match args {
            [] => return Some(words),
            [flag, prior, rest @ ..] if flag == "--prior" && words.prior.is_none() => {
                words.prior = Some(PathBuf::from(prior));
                rest
            }
            [flag, host, rest @ ..] if flag == "--retire" => {
                let digits = !host.is_empty() && host.bytes().all(|digit| digit.is_ascii_digit());
                let host = digits.then(|| host.parse().ok().and_then(Host::new))??;
                if words.retire.contains(&host) {
                    return None;
                }
                words.retire.push(host);
                rest
            }
            [flag, rest @ ..] if flag == "--uncompared" && !words.uncompared => {
                words.uncompared = true;
                rest
            }
            _ => return None,
        };
    }
}

const WORDS: &str = "optional `--prior <file>`, `--retire <host>` for each host the edit retires, and `--uncompared`";

fn check(args: &[String]) -> Result<Command, String> {
    let parsed = match args {
        [flag, config, second, candidate, rest @ ..]
            if flag == "--config" && second == "--candidate" =>
        {
            words(rest).map(|words| (config, candidate, words))
        }
        _ => None,
    };
    let (config, candidate, words) = parsed.ok_or(format!(
        "expected `--config <file> --candidate <file>` and then {WORDS} after check"
    ))?;
    Ok(Command::Check {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        words,
    })
}

fn install(args: &[String]) -> Result<Command, String> {
    let parsed = match args {
        [
            flag,
            config,
            second,
            candidate,
            third,
            sha256,
            fourth,
            lock,
            rest @ ..,
        ] if flag == "--config"
            && second == "--candidate"
            && third == "--sha256"
            && fourth == "--lock"
            && crate::file::key(sha256).is_some() =>
        {
            words(rest).map(|words| (config, candidate, sha256, lock, words))
        }
        _ => None,
    };
    let (config, candidate, sha256, lock, words) = parsed.ok_or(format!(
        "expected `--config <file> --candidate <file> --sha256 <digest> --lock <file>`, the digest as the 64 \
         lowercase hexadecimal digits `check` printed, and then {WORDS} after install"
    ))?;
    Ok(Command::Install {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        sha256: sha256.clone(),
        lock: PathBuf::from(lock),
        words,
    })
}

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// A message naming an unknown command, or stating the expected `--config <file>` for any other refused shape.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some(command) = args.first() else {
        return Err("expected `--config <file>` after the command".to_owned());
    };
    let make: fn(PathBuf) -> Command = match command.as_str() {
        "init" => |config| Command::Init { config },
        "run" => |config| Command::Run { config },
        "verdict" => |config| Command::Verdict { config },
        "check" => return check(&args[1..]),
        "install" => return install(&args[1..]),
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
