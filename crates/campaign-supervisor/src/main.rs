//! `campaign sim archive --output DIR [--cargo PATH]` builds the
//! simulation worker and publishes it as the new archive DIR, then prints
//! one JSON line naming the archive's canonical path and the `build`, `executable`,
//! `platform` and `toolchain` values a run manifest pins.
//!
//! `campaign sim run --archive DIR --manifest PATH` and `campaign sim
//! inspect BUNDLE --archive DIR`, each with optional `--artifacts DIR`,
//! `--run-id ID` and `--watchdog SECONDS`, run the archived worker as
//! [`campaign_supervisor::sim`] describes. Once a command opens its
//! artifact directory as a store, it prints one JSON line naming the directory's
//! absolute path, the class and the reason; its exit code is the class.
//! `sim capabilities --archive DIR` prints the worker listing with its artifact.
//! `sim replay BUNDLE --archive DIR` and `sim replay --from-run DIR` compare
//! fresh replay evidence. `sim reduce BUNDLE --archive DIR --output DIR`
//! writes reduction evidence into a new output directory. These commands take
//! the same artifact, run-id and watchdog options as run and inspect.
//! `sim branch BUNDLE --archive DIR --milestone NAME --suffixes N [--siblings M]` and
//! `sim explore BUNDLE --archive DIR --milestone NAME` fork from a raw bundle.
//! Suffixes admit 1..=16 and siblings admit 1..=4, defaulting to one sibling.
//! Milestones admit nonempty printable ASCII.
//! `sim session --archive DIR --manifest PATH` and `sim replay-session SESSION
//! --archive DIR` produce a windowed session. All four commands take optional
//! `--output DIR` and the artifact, run-id and watchdog options above.
//! Output defaults to the command-named directory under its artifact directory.
//! Other entries inside that artifact directory are refused before workers run.
//! Reduce requires an external output directory.
//! Malformed `sim` arguments exit 2 with one line on standard error that
//! names the subcommand and the word to correct, and then the subcommand's
//! forms of the usage; `sim` with no word, or with `--help` alone, prints
//! every form and exits 2.

#![deny(unsafe_code)]

use std::ffi::OsString;
use std::process::ExitCode;

use campaign_supervisor::exit::{Exit, Sim, Supervisor};

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut recorded = false;
    let exit = match args.first().and_then(|command| command.to_str()) {
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        Some(
            command @ ("admit" | "configure" | "show" | "status" | "dispatch" | "findings"
            | "dispose" | "triage" | "calibrate" | "report" | "corpus" | "collect"
            | "sweep" | "sweep-status" | "confirm" | "fuzz" | "fuzz-status"),
        ) => Exit::Supervisor(campaign_supervisor::campaign::run(command, &args[1..])),
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        Some("admission-probe") => Exit::Sim(admission_probe(&args[1..])),
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        Some("hardware") => Exit::Supervisor(campaign_supervisor::hardware::run(&args[1..])),
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        Some("hardware-gate") => campaign_supervisor::exit::Gate::hardware(&args[1..]),
        Some("sim") => {
            let (class, stored) = sim(&args[1..]);
            recorded = stored;
            Exit::Sim(class)
        }
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        Some("gate") => campaign_supervisor::exit::Gate::run(&args[1..]),
        Some("--help") if args.len() == 1 => {
            campaign_supervisor::output::line(COMMANDS);
            Exit::Supervisor(Supervisor::Success)
        }
        _ => {
            if let Some(word) = args.first() {
                warn(&format!(
                    "campaign: no such command {}",
                    word.to_string_lossy()
                ));
            }
            warn(COMMANDS);
            Exit::Supervisor(Supervisor::Rejected)
        }
    };
    let exit = match campaign_supervisor::output::failure() {
        Some(line) => {
            warn(line);
            if recorded {
                exit
            } else {
                campaign_supervisor::output::block_output_signal_through_the_exit_flush();
                exit.unwritten()
            }
        }
        None => exit,
    };
    ExitCode::from(exit.code())
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
use campaign_supervisor::campaign::COMMANDS;
#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
const COMMANDS: &str = "usage: campaign sim <arguments>, on 64-bit Linux only";

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn admission_probe(args: &[OsString]) -> Sim {
    let mut args = args.to_vec();
    args.insert(0, "capabilities".into());
    match launcher::launcher_args(&args) {
        Ok(launcher::Command::Launch(input, options)) => {
            campaign_supervisor::sim::sim(&input, &options).class
        }
        _ => Sim::Rejected,
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn sim(args: &[OsString]) -> (Sim, bool) {
    use launcher::{Command, launcher_args};
    match launcher_args(args) {
        Ok(Command::Archive { output, cargo }) => (launcher::archive(&output, &cargo), false),
        Ok(Command::Launch(input, options)) => {
            let ended = campaign_supervisor::sim::sim(&input, &options);
            let refusal = format!("campaign sim: {}", ended.reason);
            match &ended.artifact {
                Some(artifact) => {
                    campaign_supervisor::output::launch_line(serde_json::json!({
                        "artifact": artifact.to_str(),
                        "class": ended.class.name(),
                        "capabilities": ended.capabilities,
                        "reason": ended.reason,
                    }));
                    if ended.class != Sim::Counts {
                        warn(&refusal);
                    }
                }
                None => warn(&refusal),
            }
            (ended.class, ended.artifact.is_some())
        }
        Err(refusal) => {
            warn(&refusal);
            (Sim::Rejected, false)
        }
    }
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn sim(_: &[OsString]) -> (Sim, bool) {
    warn("campaign sim: the launcher runs on 64-bit Linux only");
    (Sim::Rejected, false)
}

/// Prints `line` to standard error; a failed write is ignored.
fn warn(line: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// The `sim` subcommands' arguments and output.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod launcher {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use campaign_supervisor::exit::Sim;
    use campaign_supervisor::sim::{Input, Options, seconds};

    use super::warn;

    pub(super) const USAGE: &str = "usage: campaign sim archive --output DIR [--cargo PATH]
       campaign sim run --archive DIR --manifest PATH [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim inspect BUNDLE --archive DIR [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim capabilities --archive DIR [--profile NAME[,NAME...]] [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim replay BUNDLE --archive DIR [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim replay --from-run DIR [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim reduce --from-run DIR --output DIR [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim reduce BUNDLE --archive DIR --output DIR [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim branch BUNDLE --archive DIR --milestone NAME --suffixes N [--siblings M] [--output DIR] [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim explore BUNDLE --archive DIR --milestone NAME [--output DIR] [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim session --archive DIR --manifest PATH [--output DIR] [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]
       campaign sim replay-session SESSION --archive DIR [--output DIR] [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]";

    /// A `sim` subcommand's arguments.
    #[derive(Debug, PartialEq)]
    pub(super) enum Command {
        Archive { output: PathBuf, cargo: PathBuf },
        Launch(Input, Options),
    }

    pub(super) fn say(line: &impl std::fmt::Display) {
        campaign_supervisor::output::line(line);
    }

    pub(super) fn archive(output: &Path, cargo: &Path) -> Sim {
        match campaign_supervisor::archive::archive(cargo, output) {
            Ok(archive) => {
                let pins = archive.pins();
                say(&serde_json::json!({
                    "build": pins.build,
                    "executable": pins.executable,
                    "path": archive.path().to_str(),
                    "platform": pins.platform,
                    "toolchain": pins.toolchain,
                }));
                Sim::Counts
            }
            Err(error) => {
                warn(&format!("campaign sim archive: {error}"));
                error.exit()
            }
        }
    }

    /// The forms of [`USAGE`] that open with `campaign sim COMMAND`, under
    /// one `usage:` label, or every form where none opens so.
    fn forms(command: &str) -> String {
        let opening = format!("campaign sim {command} ");
        let own: Vec<&str> = USAGE
            .lines()
            .map(|line| line.trim_start_matches("usage:").trim_start())
            .filter(|form| form.starts_with(&opening))
            .collect();
        if own.is_empty() {
            USAGE.to_owned()
        } else {
            format!("usage: {}", own.join("\n       "))
        }
    }

    /// Parses one launcher command with its frozen input and output paths.
    ///
    /// # Errors
    ///
    /// The lines a refused command line prints. A line with no word, or
    /// with `--help` alone, gives [`USAGE`]. An unknown subcommand gives
    /// one line that names it, then [`USAGE`]. Every other refusal gives
    /// one line that names the subcommand and the word to correct, then
    /// the subcommand's own [`forms`]: an unknown, repeated, valueless or
    /// empty option; a word outside its place; a missing input or
    /// required option; `--from-run` beside a bundle or `--archive`; a
    /// value that is no UTF-8 where text is read; and a count or a
    /// watchdog that is none.
    pub(super) fn launcher_args(args: &[OsString]) -> Result<Command, String> {
        let Some((first, mut rest)) = args.split_first() else {
            return Err(USAGE.to_owned());
        };
        if first == "--help" && rest.is_empty() {
            return Err(USAGE.to_owned());
        }
        let command = first.to_str().unwrap_or_default();
        let flags: &[&str] = match command {
            "archive" => &["--output", "--cargo"],
            "session" => &[
                "--archive",
                "--manifest",
                "--output",
                "--artifacts",
                "--run-id",
                "--watchdog",
            ],
            "run" => &[
                "--archive",
                "--manifest",
                "--artifacts",
                "--run-id",
                "--watchdog",
            ],
            "inspect" => &["--archive", "--artifacts", "--run-id", "--watchdog"],
            "capabilities" => &[
                "--archive",
                "--profile",
                "--artifacts",
                "--run-id",
                "--watchdog",
            ],
            "replay" => &[
                "--archive",
                "--from-run",
                "--artifacts",
                "--run-id",
                "--watchdog",
            ],
            "branch" => &[
                "--archive",
                "--milestone",
                "--suffixes",
                "--siblings",
                "--output",
                "--artifacts",
                "--run-id",
                "--watchdog",
            ],
            "explore" => &[
                "--archive",
                "--milestone",
                "--output",
                "--artifacts",
                "--run-id",
                "--watchdog",
            ],
            "replay-session" => &[
                "--archive",
                "--output",
                "--artifacts",
                "--run-id",
                "--watchdog",
            ],
            "reduce" => &[
                "--archive",
                "--from-run",
                "--output",
                "--artifacts",
                "--run-id",
                "--watchdog",
            ],
            _ => {
                return Err(format!(
                    "campaign sim: no such subcommand {}\n{USAGE}",
                    first.to_string_lossy()
                ));
            }
        };
        let refuse =
            |reason: String| format!("campaign sim {command}: {reason}\n{}", forms(command));
        let named = if command == "replay-session" {
            "SESSION"
        } else {
            "BUNDLE"
        };
        let dashed = |word: &OsString| word.as_encoded_bytes().starts_with(b"--");
        let mut positional = None;
        if matches!(command, "inspect" | "branch" | "explore" | "replay-session")
            || (matches!(command, "replay" | "reduce")
                && rest.first().is_some_and(|word| !dashed(word)))
        {
            let (word, more) = rest
                .split_first()
                .ok_or_else(|| refuse(format!("missing {named}")))?;
            positional = Some(word);
            rest = more;
        }
        // `inspect`, `branch`, `explore` and `replay-session` read their
        // first word as the input whatever it holds, so a line that opens
        // with an option has given the option's name as the input. A word
        // out of place or a missing option of such a line is refused with
        // this reason.
        let misplaced = positional.filter(|word| dashed(word)).map(|opening| {
            refuse(format!(
                "{named} stands ahead of the options, and the line opens with {}",
                opening.to_string_lossy()
            ))
        });
        // The refusal of a word that stands where an option's name belongs.
        // `swallowed` is the refusal of an earlier option whose value is
        // itself an option's name, which shifts each later word by one. A
        // line that holds `--from-run` takes no input ahead of its options.
        let from_run = rest.iter().any(|word| word == "--from-run");
        let unplaced = |word: &OsString, swallowed: Option<String>| {
            if let Some(refusal) = misplaced.clone().or(swallowed) {
                return refusal;
            }
            let shown = word.to_string_lossy();
            if dashed(word) {
                refuse(format!("unknown option {shown}"))
            } else if positional.is_none() && !from_run && matches!(command, "replay" | "reduce") {
                refuse(format!(
                    "{shown} stands behind an option, and {named} stands ahead of the options"
                ))
            } else {
                refuse(format!("{shown} stands where an option belongs"))
            }
        };
        let mut values = BTreeMap::new();
        let mut swallowed = None;
        while let [flag, value, more @ ..] = rest {
            let Some(flag) = flags.iter().find(|known| flag == **known) else {
                return Err(unplaced(flag, swallowed));
            };
            if value.is_empty() {
                return Err(refuse(format!("{flag} requires a nonempty value")));
            }
            if values.insert(*flag, value.clone()).is_some() {
                return Err(refuse(format!("repeated option {flag}")));
            }
            if swallowed.is_none() && flags.iter().any(|known| value == *known) {
                swallowed = Some(refuse(format!(
                    "{flag} requires a value, and {} follows it",
                    value.to_string_lossy()
                )));
            }
            rest = more;
        }
        if let [last] = rest {
            return Err(match flags.iter().find(|known| last == **known) {
                Some(flag) if misplaced.is_none() && swallowed.is_none() => {
                    refuse(format!("{flag} requires a value"))
                }
                _ => unplaced(last, swallowed),
            });
        }
        // A required option that the line lacks. Where the line opens with
        // an option, or an option took another's name as its value, that
        // is the reason: the line may hold the option's name and still
        // lack it.
        let missing = |what: &str| {
            misplaced
                .clone()
                .or_else(|| swallowed.clone())
                .unwrap_or_else(|| refuse(format!("missing {what}")))
        };
        let mut path = |flag: &str| values.remove(flag).map(PathBuf::from);
        let text = |flag: &str, value: PathBuf| {
            value
                .into_os_string()
                .into_string()
                .map_err(|_| refuse(format!("{flag} takes UTF-8 text")))
        };
        let count = |flag: &str, value: PathBuf| {
            value
                .to_str()
                .and_then(|digits| digits.parse::<u32>().ok())
                .ok_or_else(|| {
                    let shown = value.display();
                    refuse(format!("{flag} {shown} is refused: it takes a count"))
                })
        };
        if command == "archive" {
            let output = path("--output").ok_or_else(|| missing("--output"))?;
            let cargo = path("--cargo").unwrap_or_else(|| PathBuf::from("cargo"));
            return Ok(Command::Archive { output, cargo });
        }
        let archive = path("--archive").ok_or_else(|| missing("--archive"));
        let positional = positional.map(PathBuf::from);
        let input = match command {
            "run" => Input::Manifest {
                archive: archive?,
                manifest: path("--manifest").ok_or_else(|| missing("--manifest"))?,
            },
            "session" => Input::Session {
                archive: archive?,
                manifest: path("--manifest").ok_or_else(|| missing("--manifest"))?,
                output: path("--output"),
            },
            "replay-session" => Input::ReplaySession {
                archive: archive?,
                source: positional.ok_or_else(|| missing(named))?,
                output: path("--output"),
            },
            "branch" => Input::Branch {
                archive: archive?,
                bundle: positional.ok_or_else(|| missing(named))?,
                milestone: match path("--milestone") {
                    Some(name) => text("--milestone", name)?,
                    None => return Err(missing("--milestone")),
                },
                suffixes: match path("--suffixes") {
                    Some(suffixes) => count("--suffixes", suffixes)?,
                    None => return Err(missing("--suffixes")),
                },
                siblings: match path("--siblings") {
                    Some(siblings) => count("--siblings", siblings)?,
                    None => 1,
                },
                output: path("--output"),
            },
            "explore" => Input::Explore {
                archive: archive?,
                bundle: positional.ok_or_else(|| missing(named))?,
                milestone: match path("--milestone") {
                    Some(name) => text("--milestone", name)?,
                    None => return Err(missing("--milestone")),
                },
                output: path("--output"),
            },
            "inspect" => Input::Bundle {
                archive: archive?,
                bundle: positional.ok_or_else(|| missing(named))?,
            },
            "capabilities" => Input::Capabilities {
                archive: archive?,
                profiles: match path("--profile") {
                    Some(names) => text("--profile", names)?
                        .split(',')
                        .map(str::to_owned)
                        .collect(),
                    None => Vec::new(),
                },
            },
            "reduce" | "replay" => match (positional, path("--from-run")) {
                (Some(_), Some(_)) => {
                    return Err(refuse(format!(
                        "{named} and --from-run are two forms, and the line holds both"
                    )));
                }
                (None, None) => return Err(missing(&format!("{named} or --from-run"))),
                (Some(bundle), None) if command == "reduce" => Input::Reduce {
                    archive: archive?,
                    bundle,
                    output: path("--output").ok_or_else(|| missing("--output"))?,
                },
                (Some(bundle), None) => Input::Replay {
                    archive: archive?,
                    bundle,
                },
                (None, Some(_)) if archive.is_ok() => {
                    return Err(refuse(
                        "--from-run takes no --archive: the run directory records its archive"
                            .to_owned(),
                    ));
                }
                (None, Some(source)) if command == "reduce" => Input::ReduceFromRun {
                    source,
                    output: path("--output").ok_or_else(|| missing("--output"))?,
                },
                (None, Some(source)) => Input::FromRun(source),
            },
            _ => return Err(USAGE.to_owned()),
        };
        let artifacts = path("--artifacts").unwrap_or_else(|| PathBuf::from("target/kestrike-sim"));
        let run_id = match path("--run-id") {
            Some(id) => Some(text("--run-id", id)?),
            None => None,
        };
        let watchdog = match path("--watchdog") {
            Some(value) => {
                let value = text("--watchdog", value)?;
                Some(seconds(&value).map_err(|reason| refuse(format!("--watchdog {reason}")))?)
            }
            None => None,
        };
        let options = Options {
            artifacts,
            run_id,
            watchdog,
        };
        Ok(Command::Launch(input, options))
    }

    #[cfg(test)]
    mod tests {
        use std::ffi::OsString;
        use std::path::PathBuf;
        use std::time::Duration;

        use super::{Command, Input, Options, launcher_args};

        fn words(args: &[&str]) -> Vec<OsString> {
            args.iter().map(OsString::from).collect()
        }

        fn parsed(args: &[&str]) -> Option<Command> {
            launcher_args(&words(args)).ok()
        }

        /// `archive` requires `--output` and defaults `--cargo` to `cargo`.
        #[test]
        fn archive_arguments_name_one_output_and_at_most_one_cargo() {
            let archive = |output: &str, cargo: &str| {
                Some(Command::Archive {
                    output: output.into(),
                    cargo: cargo.into(),
                })
            };
            assert_eq!(parsed(&["archive", "--output", "a"]), archive("a", "cargo"));
            assert_eq!(
                parsed(&["archive", "--cargo", "c", "--output", "a"]),
                archive("a", "c")
            );
        }

        #[test]
        fn reduce_from_run_accepts_one_frozen_source_and_output() {
            assert_eq!(
                parsed(&["reduce", "--from-run", "run", "--output", "reduced"]),
                Some(Command::Launch(
                    Input::ReduceFromRun {
                        source: "run".into(),
                        output: "reduced".into()
                    },
                    Options {
                        artifacts: "target/kestrike-sim".into(),
                        run_id: None,
                        watchdog: None
                    }
                ))
            );
            for args in [
                vec!["reduce", "--from-run", "run"],
                vec!["reduce", "bundle", "--from-run", "run", "--output", "out"],
                vec![
                    "reduce",
                    "--from-run",
                    "run",
                    "--archive",
                    "build",
                    "--output",
                    "out",
                ],
            ] {
                assert_eq!(parsed(&args), None);
            }
        }

        /// `run` requires `--archive` and `--manifest`, `inspect` a bundle
        /// and `--archive`; both default the artifacts directory and leave
        /// the run id and the watchdog unset.
        #[test]
        fn run_and_inspect_arguments_name_their_input_and_archive() {
            let options = |run_id: Option<&str>, watchdog: Option<Duration>| Options {
                artifacts: PathBuf::from("target/kestrike-sim"),
                run_id: run_id.map(str::to_owned),
                watchdog,
            };
            assert_eq!(
                parsed(&["run", "--manifest", "m", "--archive", "a"]),
                Some(Command::Launch(
                    Input::Manifest {
                        archive: "a".into(),
                        manifest: "m".into()
                    },
                    options(None, None)
                ))
            );
            let watchdog = Some(Duration::from_millis(1500));
            assert_eq!(
                parsed(&[
                    "inspect",
                    "b",
                    "--archive",
                    "a",
                    "--run-id",
                    "r",
                    "--watchdog",
                    "1.5"
                ]),
                Some(Command::Launch(
                    Input::Bundle {
                        archive: "a".into(),
                        bundle: "b".into()
                    },
                    options(Some("r"), watchdog)
                ))
            );
            let Some(Command::Launch(_, given)) = parsed(&[
                "run",
                "--manifest",
                "m",
                "--archive",
                "a",
                "--artifacts",
                "x",
            ]) else {
                panic!("the arguments parse");
            };
            assert_eq!(given.artifacts, PathBuf::from("x"));
        }

        #[test]
        fn capabilities_take_their_profiles_as_one_comma_separated_value() {
            let capabilities = |profiles: &[&str]| {
                Some(Command::Launch(
                    Input::Capabilities {
                        archive: "a".into(),
                        profiles: profiles.iter().map(|name| (*name).to_owned()).collect(),
                    },
                    Options {
                        artifacts: "target/kestrike-sim".into(),
                        run_id: None,
                        watchdog: None,
                    },
                ))
            };
            assert_eq!(
                parsed(&["capabilities", "--archive", "a"]),
                capabilities(&[])
            );
            assert_eq!(
                parsed(&["capabilities", "--profile", "upload", "--archive", "a"]),
                capabilities(&["upload"])
            );
            assert_eq!(
                parsed(&["capabilities", "--archive", "a", "--profile", "b,a,,b"]),
                capabilities(&["b", "a", "", "b"])
            );
            use std::os::unix::ffi::OsStringExt as _;
            let mut bytes = words(&["capabilities", "--archive", "a", "--profile"]);
            bytes.push(OsString::from_vec(vec![b'a', 0xff]));
            assert_eq!(
                launcher_args(&bytes),
                Err(format!(
                    "campaign sim capabilities: --profile takes UTF-8 text\n{}",
                    super::forms("capabilities")
                )),
                "a value that is no UTF-8"
            );
            for refused in [
                &["capabilities", "--archive", "a", "--profile"][..],
                &["capabilities", "--archive", "a", "--profile", ""],
                &[
                    "capabilities",
                    "--archive",
                    "a",
                    "--profile",
                    "a",
                    "--profile",
                    "b",
                ],
                &["inspect", "b", "--archive", "a", "--profile", "a"],
                &["run", "--archive", "a", "--manifest", "m", "--profile", "a"],
            ] {
                assert_eq!(parsed(refused), None, "{refused:?}");
            }
        }

        #[test]
        fn forked_and_session_arguments_preserve_their_inputs() {
            let Some(Command::Launch(
                Input::Branch {
                    suffixes,
                    siblings,
                    milestone,
                    output,
                    ..
                },
                _,
            )) = parsed(&[
                "branch",
                "b",
                "--archive",
                "a",
                "--milestone",
                "pending-put",
                "--suffixes",
                "2",
                "--siblings",
                "3",
                "--output",
                "x",
            ])
            else {
                panic!("branch parses");
            };
            assert_eq!(
                (suffixes, siblings, milestone, output),
                (2, 3, "pending-put".into(), Some("x".into()))
            );
            assert!(matches!(
                parsed(&[
                    "branch",
                    "b",
                    "--archive",
                    "a",
                    "--milestone",
                    "pending-put",
                    "--suffixes",
                    "1"
                ]),
                Some(Command::Launch(Input::Branch { siblings: 1, .. }, _))
            ));
            assert!(matches!(
                parsed(&[
                    "explore",
                    "b",
                    "--archive",
                    "a",
                    "--milestone",
                    "pending-put"
                ]),
                Some(Command::Launch(Input::Explore { .. }, _))
            ));
            assert!(matches!(
                parsed(&["session", "--archive", "a", "--manifest", "m"]),
                Some(Command::Launch(Input::Session { .. }, _))
            ));
            assert!(matches!(
                parsed(&["replay-session", "s", "--archive", "a"]),
                Some(Command::Launch(Input::ReplaySession { .. }, _))
            ));
        }

        /// A refused line prints one line that names its subcommand and
        /// the word to correct, and then the subcommand's own forms. A
        /// parser that answers each of these lines with every form of the
        /// usage and no cause fails each row; a reason that names another
        /// word fails its row.
        #[test]
        fn a_refused_line_names_its_subcommand_and_the_word_to_correct() {
            let replay = "usage: campaign sim replay BUNDLE --archive DIR [--artifacts DIR] \
                          [--run-id ID] [--watchdog SECONDS]\n       campaign sim replay \
                          --from-run DIR [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]";
            assert_eq!(super::forms("replay"), replay);
            assert_eq!(super::forms("nosuch"), super::USAGE);
            // The first form of the usage carries its label, a subcommand
            // can hold two forms apart from each other, and `replay` opens
            // the name of `replay-session`.
            assert_eq!(
                super::forms("archive"),
                "usage: campaign sim archive --output DIR [--cargo PATH]"
            );
            assert_eq!(
                super::forms("reduce"),
                "usage: campaign sim reduce --from-run DIR --output DIR [--artifacts DIR] \
                 [--run-id ID] [--watchdog SECONDS]\n       campaign sim reduce BUNDLE \
                 --archive DIR --output DIR [--artifacts DIR] [--run-id ID] [--watchdog \
                 SECONDS]"
            );
            assert_eq!(
                super::forms("replay-session"),
                "usage: campaign sim replay-session SESSION --archive DIR [--output DIR] \
                 [--artifacts DIR] [--run-id ID] [--watchdog SECONDS]"
            );
            assert_eq!(
                launcher_args(&words(&["replay", "--from-run", "r", "--archive", "a"])),
                Err(format!(
                    "campaign sim replay: --from-run takes no --archive: the run directory \
                     records its archive\n{replay}"
                ))
            );
            assert_eq!(
                launcher_args(&words(&["nosuch", "--archive", "a"])),
                Err(format!(
                    "campaign sim: no such subcommand nosuch\n{}",
                    super::USAGE
                ))
            );
            for whole in [&[][..], &["--help"]] {
                assert_eq!(launcher_args(&words(whole)), Err(super::USAGE.to_owned()));
            }
            for (line, reason) in [
                (
                    &["inspect", "--archive", "a", "b"][..],
                    "inspect: BUNDLE stands ahead of the options, and the line opens with --archive",
                ),
                (
                    &["inspect", "--archive", "a"],
                    "inspect: BUNDLE stands ahead of the options, and the line opens with --archive",
                ),
                (
                    &["replay", "--archive", "a", "b"],
                    "replay: b stands behind an option, and BUNDLE stands ahead of the options",
                ),
                (
                    &["capabilities", "b", "--archive", "a"],
                    "capabilities: b stands where an option belongs",
                ),
                (
                    &["reduce", "b", "--archive", "a"],
                    "reduce: missing --output",
                ),
                (&["inspect", "b"], "inspect: missing --archive"),
                (&["run", "--archive", "a"], "run: missing --manifest"),
                (&["replay"], "replay: missing BUNDLE or --from-run"),
                (&["replay-session"], "replay-session: missing SESSION"),
                (
                    &["replay", "b", "--from-run", "r", "--archive", "a"],
                    "replay: BUNDLE and --from-run are two forms, and the line holds both",
                ),
                (
                    &["replay", "--from-run", "--artifacts", "x"],
                    "replay: --from-run requires a value, and --artifacts follows it",
                ),
                (
                    &["run", "--archive", "--manifest"],
                    "run: --archive requires a value, and --manifest follows it",
                ),
                (
                    &["reduce", "--from-run", "r", "out"],
                    "reduce: out stands where an option belongs",
                ),
                (
                    &["reduce", "--output", "o", "out", "--from-run", "r"],
                    "reduce: out stands where an option belongs",
                ),
                (&["archive", "--out", "a"], "archive: unknown option --out"),
                (
                    &["archive", "--output"],
                    "archive: --output requires a value",
                ),
                (
                    &["archive", "--output", ""],
                    "archive: --output requires a nonempty value",
                ),
                (
                    &["archive", "--output", "a", "--output", "b"],
                    "archive: repeated option --output",
                ),
                (
                    &["inspect", "b", "--archive", "a", "--watchdog", "1m"],
                    "inspect: --watchdog \"1m\" is no positive number of seconds up to 4294967295",
                ),
                (
                    &[
                        "branch",
                        "b",
                        "--archive",
                        "a",
                        "--milestone",
                        "m",
                        "--suffixes",
                        "two",
                    ],
                    "branch: --suffixes two is refused: it takes a count",
                ),
            ] {
                let refused = launcher_args(&words(line)).expect_err("the line is refused");
                let (first, usage) = refused.split_once('\n').expect("a reason and its forms");
                assert_eq!(first, format!("campaign sim {reason}"), "{line:?}");
                assert_eq!(usage, super::forms(line[0]), "{line:?}");
            }
        }

        /// A repeated, unknown, misplaced, valueless or empty flag, a
        /// missing required flag, a stray argument, a refused watchdog and
        /// another subcommand are refused.
        #[test]
        fn malformed_arguments_are_refused() {
            for refused in [
                &["archive"][..],
                &["archive", "--output"],
                &["archive", "--output", "a", "--output", "b"],
                &["archive", "--output", "a", "--watchdog", "1"],
                &["archive", "--output", "a", "extra"],
                &["archive", "--output", ""],
                &["archive", "--output", "a", "--cargo", ""],
                &["run", "--manifest", "m", "--archive", "a", "--run-id", ""],
                &["run", "--archive", "a"],
                &["run", "--archive", "a", "--manifest", "m", "--output", "x"],
                &[
                    "explore",
                    "b",
                    "--archive",
                    "a",
                    "--milestone",
                    "m",
                    "--suffixes",
                    "3",
                ],
                &[
                    "explore",
                    "b",
                    "--archive",
                    "a",
                    "--milestone",
                    "m",
                    "--siblings",
                    "2",
                ],
                &["run", "--manifest", "m"],
                &["run", "--manifest", "m", "--archive", "a", "--cargo", "c"],
                &[
                    "run",
                    "--manifest",
                    "m",
                    "--archive",
                    "a",
                    "--watchdog",
                    "0",
                ],
                &["inspect", "--archive", "a"],
                &["inspect", "b", "--manifest", "m", "--archive", "a"],
                &["inspect", "b", "c", "--archive", "a"],
                &["replay", "b", "--from-run", "r", "--archive", "a"],
                &["replay", "--from-run", "r", "--archive", "a"],
                &["reduce", "b", "--archive", "a"],
                &["capabilities", "b", "--archive", "a"],
                &["explore", "b", "--archive", "a"],
                &[],
            ] {
                assert_eq!(parsed(refused), None, "{refused:?}");
            }
        }
    }
}
