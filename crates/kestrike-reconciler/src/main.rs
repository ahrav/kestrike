//! The `kestrike-reconciler` binary: parses the command line and runs one command, exiting with one of `cli`'s
//! codes.
//!
//! `run` constructs the store table and the EC2 zone listings from `kestrike_aws` ([`aws`]) and hands them to
//! `run::serve`. The run sends only `DescribeTable`, `GetItem`, `DescribeVolumes`, `DescribeVolumeStatus` and
//! `DescribeInstanceStatus`.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use kestrike_reconciler::aws;
use kestrike_reconciler::check::{self, Checked};
use kestrike_reconciler::cli::{self, Command};
use kestrike_reconciler::config::{self, Service};
use kestrike_reconciler::run::{self, Exit};
use kestrike_reconciler::signal;
use kestrike_reconciler::state::State;

fn main() -> ExitCode {
    let args: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect();
    let parsed = args
        .map_err(|arg| format!("argument {arg:?} is not valid UTF-8"))
        .and_then(|args| cli::parse(&args));
    let command = match parsed {
        Ok(command) => command,
        Err(error) => {
            cli::report(format_args!("{error}\n{}", cli::USAGE.trim_end()));
            return ExitCode::from(cli::EXIT_CONFIG);
        }
    };
    let (config, serve): (_, fn(&Service) -> u8) = match &command {
        Command::Check { config, candidate } => return ExitCode::from(checked(config, candidate)),
        Command::Init { config } => (config, init),
        Command::Run { config } => (config, run),
    };
    let service = match config::load(config) {
        Ok(service) => service,
        Err(error) => {
            cli::report(format_args!("{}: {error}", config.display()));
            return ExitCode::from(cli::EXIT_CONFIG);
        }
    };
    ExitCode::from(serve(&service))
}

/// Runs `check` and prints its outcome: on standard output the comparison with one phrase a line for what the
/// candidate changes, or on standard error the first failed check.
fn checked(config: &Path, candidate: &Path) -> u8 {
    let shown = candidate.display();
    match check::check(config, candidate) {
        Ok(Checked::Repeats) => {
            let _ = writeln!(
                std::io::stdout(),
                "kestrike-reconciler: candidate {shown}: it repeats the configured directory file: the same \
                 version, listing and keys"
            );
            cli::EXIT_OK
        }
        Ok(Checked::Succeeds(phrases)) => {
            let mut text = format!(
                "kestrike-reconciler: candidate {shown}: a loop that last admitted the configured directory \
                 file admits it\n"
            );
            for phrase in phrases {
                text.push_str("  ");
                text.push_str(&phrase);
                text.push('\n');
            }
            let _ = std::io::stdout().write_all(text.as_bytes());
            cli::EXIT_OK
        }
        Err(check::Refused::Config(error)) => {
            cli::report(format_args!("{}: {error}", config.display()));
            cli::EXIT_CONFIG
        }
        Err(refused) => {
            cli::report(format_args!("candidate {shown}: {refused}"));
            cli::EXIT_CONFIG
        }
    }
}

fn init(service: &Service) -> u8 {
    match State::create(service.state()).and_then(|state| state.init()) {
        Ok(()) => {
            let _ = writeln!(
                std::io::stdout(),
                "kestrike-reconciler: recorded the empty watermark in {}",
                service.state().display()
            );
            cli::EXIT_OK
        }
        Err(error) => {
            cli::report(format_args!(
                "state directory {}: {error}",
                service.state().display()
            ));
            cli::EXIT_STATE
        }
    }
}

fn run(service: &Service) -> u8 {
    let (instances, volumes) =
        aws::listings(service).expect("config::load accepted the zone's listings");
    let exit = run::serve(
        service,
        || aws::table(service),
        instances,
        volumes,
        signal::boot_us,
    );
    if !matches!(exit, Exit::Stopped) {
        cli::report(format_args!("{exit}"));
    }
    exit.code()
}
