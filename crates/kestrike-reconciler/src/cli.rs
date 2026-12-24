//! The command line, `kestrike-reconciler <command> --config <file>` or `kestrike-reconciler schema`, and the
//! process's exit codes.

use std::fmt;
use std::io::Write;
use std::path::PathBuf;

/// `init` recorded the watermark, `run` stopped on SIGTERM or SIGINT after its tick in progress, or `verdict` read
/// the zone's volumes complete, whatever the verdicts it printed, or `schema` wrote its line.
pub const EXIT_OK: u8 = 0;
/// The store table failed to open, the signal handlers failed to install, the boot clock failed to read (`run`,
/// and `verdict` ahead of its one read), or the status writer's draw from the operating system's entropy failed. A
/// boot clock that fails to read at the end of the withdrawing tick exits [`EXIT_WITHDRAWN`]. For `schema`,
/// standard output refused the command's one line.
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

pub const USAGE: &str = "usage: kestrike-reconciler init --config <file>\n       kestrike-reconciler run --config <file>\n       kestrike-reconciler verdict --config <file>\n       kestrike-reconciler schema\n";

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
    /// Prints the status schema this executable seals, as the line a run prints (`status::schema_line`). It takes
    /// no argument, loads no configuration, opens neither the state directory nor the store table and sends no
    /// request.
    Schema,
}

/// The command `args`, the arguments after the program name, name.
///
/// # Errors
///
/// A message naming an unknown command, stating that `schema` takes no argument, or stating the expected
/// `--config <file>` for any other refused shape.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some(command) = args.first() else {
        return Err("expected `--config <file>` after the command".to_owned());
    };
    let make: fn(PathBuf) -> Command = match command.as_str() {
        "init" => |config| Command::Init { config },
        "run" => |config| Command::Run { config },
        "verdict" => |config| Command::Verdict { config },
        "schema" if args.len() == 1 => return Ok(Command::Schema),
        "schema" => return Err("`schema` takes no argument".to_owned()),
        other => return Err(format!("unknown command {other:?}")),
    };
    match &args[1..] {
        [flag, config] if flag == "--config" => Ok(make(PathBuf::from(config))),
        _ => Err("expected `--config <file>` after the command".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(words: &[&str]) -> Result<Command, String> {
        let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        parse(&words)
    }

    /// `schema` stands alone: any word behind it is refused by a message that names the command, and the
    /// message for a command that takes a configuration stays the one that states `--config <file>`.
    #[test]
    fn schema_is_a_command_that_takes_no_argument() {
        assert_eq!(parsed(&["schema"]), Ok(Command::Schema));
        for behind in [
            &["--config", "/etc/c.json"][..],
            &["--config"],
            &["schema"],
            &[""],
        ] {
            let words: Vec<&str> = ["schema"].iter().chain(behind).copied().collect();
            assert_eq!(
                parsed(&words),
                Err("`schema` takes no argument".to_owned()),
                "{words:?}"
            );
        }
        assert_eq!(
            parsed(&["run"]),
            Err("expected `--config <file>` after the command".to_owned())
        );
        assert_eq!(
            parsed(&["Schema"]),
            Err("unknown command \"Schema\"".to_owned())
        );
    }

    /// The usage names every command `parse` takes, each on a line of its own.
    #[test]
    fn the_usage_names_each_command_once() {
        let lines: Vec<&str> = USAGE.lines().collect();
        assert_eq!(lines.len(), 4, "{USAGE}");
        for (line, word) in lines.iter().zip(["init", "run", "verdict", "schema"]) {
            let named = line.trim_start_matches("usage:").trim_start();
            let mut words = named.split(' ');
            assert_eq!(words.next(), Some("kestrike-reconciler"), "{line}");
            assert_eq!(words.next(), Some(word), "{line}");
            let rest: Vec<&str> = words.collect();
            let takes: &[&str] = if word == "schema" {
                &[]
            } else {
                &["--config", "<file>"]
            };
            assert_eq!(rest, takes, "{line}");
            let shape: Vec<&str> = std::iter::once(word)
                .chain(takes.iter().map(|w| if *w == "<file>" { "/c" } else { *w }))
                .collect();
            assert!(parsed(&shape).is_ok(), "{shape:?}");
        }
    }
}
