//! The command line, `kestrike-reconciler <command> --config <file>`, `kestrike-reconciler marks <file>`,
//! `kestrike-reconciler format-set`, `kestrike-reconciler running-file [--kept <file>]...` or
//! `kestrike-reconciler replace <order> <flags>`, and the process's exit codes. `sealed` takes an optional
//! `--field <name>` behind its configuration, `report` the path of a host report file and `running-file` the path of
//! each kept executable; [`parse`] judges each ahead of any read.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use kestrike::failover::records::Host;

use crate::attempt::Ruling;
use crate::check::{Prior, Words};
use crate::part::Field;
use crate::replace::{Begin, Order};

/// `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, `verdict` read
/// the zone's volumes complete, whatever the verdicts it printed, `sealed` printed the zone part of a sealed
/// status its reader accepted, `report` printed a host report its reader accepted, `format-set` printed the
/// set its build declares, `running-file` read every digest it names, or `replace` found the unit running on the
/// files that its order put in place.
/// `init`, `verdict`, `check`, `install`, `sealed`, `report`, `running-file` and `replace` return [`EXIT_OK`] only if
/// the report write succeeds ([`reported`]).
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
/// not be read, so no set is printed, or the set could not be written. For `replace`, the preparation was refused
/// ahead of every act.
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
/// `replace` printed what a person judges, the unit's holds or the `verdict` at which its call was to end, and no file
/// that a unit reads was changed.
pub const EXIT_JUDGED: u8 = 11;
/// A line of `replace`'s record was not written, and the order ended ahead of its next act.
pub const EXIT_UNRECORDED: u8 = 12;
/// `replace` replaced nothing, and the unit runs again on the files that were to be replaced.
pub const EXIT_RETURNED: u8 = 13;
/// What stands, or the record, allows `replace` no act, and the escalation owner has the next word.
pub const EXIT_NOTHING: u8 = 14;

pub const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       kestrike-reconciler run --config <file>\n       kestrike-reconciler verdict --config <file>\n       kestrike-reconciler marks <file>\n       kestrike-reconciler check --config <file> --candidate <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--lost <host>]... [--uncompared]\n       kestrike-reconciler install --config <file> --candidate <file> --sha256 <digest> --lock <file> --directory <file> [--prior <file> --prior-sha256 <digest>] [--retire <host>]... [--lost <host>]... [--uncompared]\n       kestrike-reconciler format-set\n       kestrike-reconciler sealed --config <file> [--field <name>]\n       kestrike-reconciler report --config <file> <report file>\n       kestrike-reconciler running-file [--kept <file>]...\n       kestrike-reconciler replace upgrade --attempt <directory> --lock <hold file> --build <file> --sha256 <digest> --unit <file> --outgoing <digest> --ruled-out <none | digest --by <entry>> [--no-hold-stands <digest>] [--until verdict]\n       kestrike-reconciler replace way-back --former <file> [--differs <field>]... and the words of `replace upgrade`\n       kestrike-reconciler replace resume --attempt <directory> --lock <hold file> --ruled-out <none | digest --by <entry>> [--no-hold-stands <digest>]\n";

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
    /// Prints which file the unit's main process executes at the word's read and the SHA-256 of each executable
    /// the deployment can start: the file at the unit's path and each file of `kept`, in the command line's
    /// order (`running_file`). It starts no file that it names and writes nothing.
    RunningFile {
        kept: Vec<PathBuf>,
    },
    /// Replaces the unit's executable, its configuration and its unit file in one recorded attempt, or goes on
    /// with an attempt from its record (`replace`).
    Replace(Order),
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

fn words(mut args: &[String]) -> Option<Words> {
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
                sha256 = Some(digest(text)?);
                rest
            }
            [flag, host, rest @ ..] if flag == "--retire" => {
                named(&mut words.retire, host)?;
                rest
            }
            [flag, host, rest @ ..] if flag == "--lost" => {
                named(&mut words.lost, host)?;
                rest
            }
            [flag, rest @ ..] if flag == "--uncompared" && !words.uncompared => {
                words.uncompared = true;
                rest
            }
            _ => return None,
        };
    }
    words.prior = match (prior, sha256) {
        (Some(path), Some(sha256)) if !words.uncompared => Some(Prior { path, sha256 }),
        (None, None) => None,
        _ => return None,
    };
    Some(words)
}

const WORDS: &str = "optional `--prior <file> --prior-sha256 <digest>`, `--retire <host>` for each host the edit \
                     retires, `--lost <host>` beside it for each such host that the compared directory does \
                     not list `draining`, and `--uncompared`, which excludes `--prior`";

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
            fifth,
            directory,
            rest @ ..,
        ] if flag == "--config"
            && second == "--candidate"
            && third == "--sha256"
            && fourth == "--lock"
            && fifth == "--directory" =>
        {
            let named = digest(sha256).zip(words(rest));
            named.map(|(sha256, words)| (config, candidate, sha256, lock, directory, words))
        }
        _ => None,
    };
    let (config, candidate, sha256, lock, directory, words) = parsed.ok_or(format!(
        "expected `--config <file> --candidate <file> --sha256 <digest> --lock <file> --directory <file>`, each \
         digest as 64 lowercase hexadecimal digits, and then {WORDS} after install"
    ))?;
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

/// The `replace` command of `args`, the arguments behind the word: `upgrade`, `way-back` or `resume`, and then each
/// of its flags with one value, in any order. Every path is absolute, only `--differs` may stand twice, and it
/// stands on the way back alone. An attempt that begins rules out none but the outgoing build.
fn replace(args: &[String]) -> Option<Command> {
    let (kind, rest) = args.split_first()?;
    let (pairs, []) = rest.as_chunks::<2>() else {
        return None;
    };
    let (mut given, mut differs) = (BTreeMap::new(), BTreeSet::new());
    for [flag, value] in pairs {
        let first = match flag.as_str() {
            "--differs" => differs.insert(value.clone()),
            flag => given.insert(flag, value.as_str()).is_none(),
        };
        first.then_some(())?;
    }
    let mut take = |flag: &str| given.remove(flag);
    let path = |value: Option<&str>| value.map(PathBuf::from).filter(|path| path.is_absolute());
    let ruled_out = match (take("--ruled-out")?, take("--by")) {
        ("none", None) => None,
        (sha256, Some(by)) if !by.is_empty() => {
            let (sha256, by) = (digest(sha256)?, by.to_owned());
            Some(Ruling { sha256, by })
        }
        _ => return None,
    };
    let no_hold = match take("--no-hold-stands") {
        Some(sha256) => Some(digest(sha256)?),
        None => None,
    };
    let (attempt, lock) = (path(take("--attempt"))?, path(take("--lock"))?);
    let begin = match kind.as_str() {
        "resume" => None,
        "upgrade" | "way-back" => Some(Begin {
            build: path(take("--build"))?,
            sha256: digest(take("--sha256")?)?,
            unit: path(take("--unit"))?,
            outgoing: digest(take("--outgoing")?)?,
            former: match kind.as_str() {
                "upgrade" => None,
                _ => Some(path(take("--former"))?),
            },
            differs: std::mem::take(&mut differs),
            tries: match take("--until") {
                Some(until) => (until == "verdict").then_some(true)?,
                None => false,
            },
        }),
        _ => return None,
    };
    let apart = begin.as_ref().is_none_or(|begin| {
        let outgoing = |ruling: &Ruling| ruling.sha256 == begin.outgoing;
        ruled_out.as_ref().is_none_or(outgoing)
            && (begin.former.is_some() || begin.differs.is_empty())
    });
    let order = Order {
        attempt,
        lock,
        ruled_out,
        no_hold,
        begin,
    };
    (apart && given.is_empty() && differs.is_empty()).then_some(Command::Replace(order))
}

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// `parse` names unknown commands and reports that `--help` and `-h` must appear alone and that `format-set` takes
/// no argument. For empty input or malformed `init`, `run`, or `verdict` arguments, it reports the expected
/// `--config <file>`. It forwards errors from `check`. For `sealed` it reports the expected words or a `--field`
/// name that names no field, for `report` the expected `--config <file> <report file>`, for `running-file` the
/// expected `--kept <file>` words, and for `replace` its three orders and the form of their flags.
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
        "replace" => {
            let expected = "expected `upgrade`, `way-back` or `resume` after replace and then the flags of its usage \
                            line, each once and with a value, each path absolute and each digest as 64 lowercase \
                            hexadecimal digits";
            return replace(&args[1..]).ok_or_else(|| expected.to_owned());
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
