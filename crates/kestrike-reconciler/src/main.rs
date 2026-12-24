//! The `kestrike-reconciler` binary: parses the command line and runs one command, exiting with one of `cli`'s
//! codes.
//!
//! `run` constructs the store table and the EC2 zone listings from `kestrike_aws` ([`aws`]) and hands them to
//! `run::serve`. The run sends only `DescribeTable`, `GetItem`, `DescribeVolumes`, `DescribeVolumeStatus` and
//! `DescribeInstanceStatus`.
//!
//! `verdict` constructs the zone listings, which sends no request, and hands `process::verdict` the zone's bounds
//! and the volume listing, and nothing else; that function runs the command over the boot clock and standard
//! output and returns its exit code. It sends only `DescribeVolumes` and `DescribeVolumeStatus`, and it opens
//! neither the state directory nor the store table. Cases run `process::verdict` over a volume listing of their
//! own, in a process of its own; no case runs `fn verdict` here, whose listing calls the provider.
//!
//! `schema` prints the line `status_schema=<n>` that a run prints ahead of its first sealed status
//! (`status::schema_line`) and exits. It loads no configuration, opens neither the state directory nor the store
//! table and sends no request, so the schema an executable seals is read from that executable ahead of its
//! start.

use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::path::Path;
use std::process::ExitCode;

use kestrike_reconciler::aws;
use kestrike_reconciler::check::{self, Refused};
use kestrike_reconciler::cli::{self, Command};
use kestrike_reconciler::config::{self, Service};
use kestrike_reconciler::process;
use kestrike_reconciler::run::{self, Exit};
use kestrike_reconciler::signal;
use kestrike_reconciler::state::{LockedState, StateError};

fn main() -> ExitCode {
    if let Err(error) = kestrike::soak::limits_as_errors() {
        cli::report(format_args!("signal handlers: {error}"));
        return ExitCode::from(cli::EXIT_OPEN);
    }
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
    let (config, serve): (_, fn(&Service) -> u8) = match command {
        Command::Check {
            config,
            candidate,
            prior,
        } => return ExitCode::from(check(&config, &candidate, prior.as_deref())),
        Command::Schema => return ExitCode::from(schema()),
        Command::Init { config } => (config, init),
        Command::Run { config } => (config, run),
        Command::Verdict { config } => (config, verdict),
    };
    let service = match config::load(&config) {
        Ok(service) => service,
        Err(error) => {
            cli::report(format_args!("{}: {error}", config.display()));
            return ExitCode::from(cli::EXIT_CONFIG);
        }
    };
    ExitCode::from(serve(&service))
}

fn check(config: &Path, candidate: &Path, prior: Option<&Path>) -> u8 {
    let shown = candidate.display();
    match check::check(config, candidate, prior) {
        Ok(checked) => {
            let _ = writeln!(
                std::io::stdout(),
                "kestrike-reconciler: candidate {shown}: {checked}"
            );
            cli::EXIT_OK
        }
        Err(Refused::Config(error)) => {
            cli::report(format_args!("{}: {error}", config.display()));
            cli::EXIT_CONFIG
        }
        Err(refused) => {
            cli::report(format_args!("candidate {shown}: {refused}"));
            cli::EXIT_CONFIG
        }
    }
}

/// Writes the schema line to standard output. A refused write is named on standard error and exits
/// [`cli::EXIT_OPEN`], since the line is the command's whole result.
fn schema() -> u8 {
    let line = format!("{}\n", kestrike_reconciler::status::schema_line());
    let wrote = std::io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .and_then(|descriptor| File::from(descriptor).write_all(line.as_bytes()));
    match wrote {
        Ok(()) => cli::EXIT_OK,
        Err(error) => {
            cli::report(format_args!("standard output: {error}"));
            cli::EXIT_OPEN
        }
    }
}

fn init(service: &Service) -> u8 {
    let locked = LockedState::create(service.state());
    if let Err(error) = locked
        .as_ref()
        .map_or(Ok(()), |locked| service.outside(locked))
    {
        cli::report(format_args!("{error}"));
        return cli::EXIT_CONFIG;
    }
    match locked
        .and_then(LockedState::swept)
        .and_then(|state| state.init())
    {
        Ok(()) => {
            let _ = writeln!(
                std::io::stdout(),
                "kestrike-reconciler: recorded the empty watermark in {}\nkestrike-reconciler: {}",
                service.state().display(),
                service.times()
            );
            cli::EXIT_OK
        }
        Err(error) => {
            refused_state(service, &error);
            cli::EXIT_STATE
        }
    }
}

/// Names a refused state directory on standard error by its configured path and the error, for `init` and for
/// `run` alike.
fn refused_state(service: &Service, error: &StateError) {
    cli::report(format_args!(
        "state directory {}: {error}",
        service.state().display()
    ));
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
    match &exit {
        Exit::Stopped => {}
        Exit::State(error) => refused_state(service, error),
        exit => cli::report(format_args!("{exit}")),
    }
    exit.code()
}

fn verdict(service: &Service) -> u8 {
    let (_, mut volumes) =
        aws::listings(service).expect("config::load accepted the zone's listings");
    process::verdict(service.bounds(), &mut volumes)
}
