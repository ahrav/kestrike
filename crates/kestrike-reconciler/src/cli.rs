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

/// Every flag a command of this program takes. A refusal that opens `expected ` copies a word of the command
/// line only where the word is one of these, `--help`, `-h` or `format-set`, and names every other word by its
/// place, so such a line holds no text of a path, a digest or a flag given by mistake.
const FLAGS: [&str; 9] = [
    "--config",
    "--candidate",
    "--sha256",
    "--lock",
    "--directory",
    "--prior",
    "--prior-sha256",
    "--retire",
    "--uncompared",
];

const FILE: &str = "a file";
const DIGEST: &str = "64 lowercase hexadecimal digits";
const HOST: &str = "a host's number above zero in decimal digits";

/// What stands at index `at` of `line`, as the end of a refusal: the command line's end, a flag of [`FLAGS`], or
/// no text for any other word.
fn stands(line: &[String], at: usize) -> String {
    match line.get(at) {
        None => ", where the command line ends".to_owned(),
        Some(word) => match FLAGS.iter().find(|flag| *flag == word) {
            Some(flag) => format!(", where `{flag}` stands"),
            None => String::new(),
        },
    }
}

/// The refusal of the word at index `at` of `line`, where the value of `flag`, a word of `kind`, is expected.
fn value_refused(line: &[String], at: usize, flag: &str, kind: &str) -> String {
    let (place, stands) = (at + 1, stands(line, at));
    format!("expected {kind} as word {place}, the value of `{flag}`{stands}")
}

/// The word behind `flag`, where `flag` stands at index `at` of `line` and a word follows it.
fn value<'a>(line: &'a [String], at: usize, flag: &str, kind: &str) -> Result<&'a String, String> {
    if line.get(at).map(String::as_str) != Some(flag) {
        let (place, stands) = (at + 1, stands(line, at));
        return Err(format!("expected `{flag}` as word {place}{stands}"));
    }
    line.get(at + 1)
        .ok_or_else(|| value_refused(line, at + 1, flag, kind))
}

fn digest_value(line: &[String], at: usize, flag: &str) -> Result<String, String> {
    let text = value(line, at, flag, DIGEST)?;
    digest(text).ok_or_else(|| value_refused(line, at + 1, flag, DIGEST))
}

/// Refuses a word at index `at` of `line`, where the command line ends.
fn ended(line: &[String], at: usize) -> Result<(), String> {
    match line.get(at) {
        None => Ok(()),
        Some(_) => Err(format!("expected no word {}{}", at + 1, stands(line, at))),
    }
}

/// The optional words of `check` and `install`, which stand from index `at` of `line` in any order.
fn words(line: &[String], mut at: usize) -> Result<Words, String> {
    let mut words = Words::default();
    let (mut prior, mut sha256) = (None, None);
    while let Some(flag) = line.get(at) {
        let once = |given: bool| {
            if given {
                let place = at + 1;
                return Err(format!(
                    "expected `{flag}` once, and word {place} gives it again"
                ));
            }
            Ok(())
        };
        at = match flag.as_str() {
            "--prior" => {
                once(prior.is_some())?;
                prior = Some(PathBuf::from(value(line, at, "--prior", FILE)?));
                at + 2
            }
            "--prior-sha256" => {
                once(sha256.is_some())?;
                sha256 = Some(digest_value(line, at, "--prior-sha256")?);
                at + 2
            }
            "--retire" => {
                let host = value(line, at, "--retire", HOST)?;
                let digits = !host.is_empty() && host.bytes().all(|digit| digit.is_ascii_digit());
                let host = digits
                    .then(|| host.parse().ok().and_then(Host::new))
                    .flatten()
                    .ok_or_else(|| value_refused(line, at + 1, "--retire", HOST))?;
                if words.retire.contains(&host) {
                    let place = at + 2;
                    return Err(format!(
                        "expected each host of `--retire` once, and word {place} gives one again"
                    ));
                }
                words.retire.push(host);
                at + 2
            }
            "--uncompared" => {
                once(words.uncompared)?;
                words.uncompared = true;
                at + 1
            }
            _ => {
                let (place, stands) = (at + 1, stands(line, at));
                return Err(format!(
                    "expected `--prior`, `--prior-sha256`, `--retire` or `--uncompared` as word {place}{stands}"
                ));
            }
        };
    }
    words.prior = match (prior, sha256) {
        (Some(_), Some(_)) if words.uncompared => {
            return Err("expected no `--prior` beside `--uncompared`".to_owned());
        }
        (Some(path), Some(sha256)) => Some(Prior { path, sha256 }),
        (None, None) => None,
        (Some(_), None) => {
            return Err("expected `--prior-sha256 <digest>` beside `--prior`".to_owned());
        }
        (None, Some(_)) => {
            return Err("expected `--prior <file>` beside `--prior-sha256`".to_owned());
        }
    };
    Ok(words)
}

fn check(line: &[String]) -> Result<Command, String> {
    let config = value(line, 1, "--config", FILE)?;
    let candidate = value(line, 3, "--candidate", FILE)?;
    Ok(Command::Check {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        words: words(line, 5)?,
    })
}

fn install(line: &[String]) -> Result<Command, String> {
    let config = value(line, 1, "--config", FILE)?;
    let candidate = value(line, 3, "--candidate", FILE)?;
    let sha256 = digest_value(line, 5, "--sha256")?;
    let lock = value(line, 7, "--lock", FILE)?;
    let directory = value(line, 9, "--directory", FILE)?;
    Ok(Command::Install {
        config: PathBuf::from(config),
        candidate: PathBuf::from(candidate),
        sha256,
        lock: PathBuf::from(lock),
        directory: PathBuf::from(directory),
        words: words(line, 11)?,
    })
}

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// A refusal opens `unknown command ` for a first word that names no command, which it quotes, and `expected `
/// for every other cause, the two openings the runbooks count in a refused run's standard error. Behind
/// `expected ` it names the first word that departs from the command's form by its place, word 1 being the
/// command, with the word or the kind of value the form has there; where that word is a flag of [`FLAGS`] the
/// refusal names it, and it copies no other text of an argument. A flag given twice, a `--retire` host given
/// twice and a `--prior` that stands without `--prior-sha256`, without `--prior` or beside `--uncompared` are
/// each named as such. An argument that holds a control character is refused ahead of every other check, by
/// its place.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let control = |arg: &String| arg.chars().any(char::is_control);
    if let Some(at) = args.iter().position(control) {
        let place = at + 1;
        return Err(format!(
            "expected no control character, and word {place} holds one"
        ));
    }
    let Some(command) = args.first() else {
        return Err("expected a command as word 1, where the command line ends".to_owned());
    };
    let make: fn(PathBuf) -> Command = match command.as_str() {
        "init" => |config| Command::Init { config },
        "run" => |config| Command::Run { config },
        "verdict" => |config| Command::Verdict { config },
        "check" => return check(args),
        "install" => return install(args),
        "marks" => {
            let file = args
                .get(1)
                .ok_or("expected a file as word 2, where the command line ends")?;
            ended(args, 2)?;
            return Ok(Command::Marks {
                file: PathBuf::from(file),
            });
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
                _ => Err("expected no argument after `format-set`".to_owned()),
            };
        }
        other => return Err(format!("unknown command {other:?}")),
    };
    let config = value(args, 1, "--config", FILE)?;
    ended(args, 3)?;
    Ok(make(PathBuf::from(config)))
}

/// The refusal of a command line whose word at index `at` of the words behind the program's name is no valid
/// UTF-8. It opens as every refusal of [`parse`] does, names the word by its place and copies no byte of it.
pub fn not_text(at: usize) -> String {
    let place = at + 1;
    format!("expected valid UTF-8, and word {place} holds another byte")
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
