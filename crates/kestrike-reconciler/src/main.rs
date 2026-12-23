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

use std::io::Write;
use std::process::ExitCode;

use kestrike_reconciler::aws;
use kestrike_reconciler::cli::{self, Command};
use kestrike_reconciler::config::{self, Service};
use kestrike_reconciler::process;
use kestrike_reconciler::run::{self, Exit};
use kestrike_reconciler::signal;
use kestrike_reconciler::state::{State, StateError};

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
    let (Command::Init { config } | Command::Run { config } | Command::Verdict { config }) =
        &command;
    let service = match config::load(config) {
        Ok(service) => service,
        Err(error) => {
            cli::report(format_args!("{}: {error}", config.display()));
            return ExitCode::from(cli::EXIT_CONFIG);
        }
    };
    ExitCode::from(match command {
        Command::Init { .. } => init(&service),
        Command::Run { .. } => run(&service),
        Command::Verdict { .. } => verdict(&service),
    })
}

fn init(service: &Service) -> u8 {
    if let Err(error) = kestrike::soak::limits_as_errors() {
        cli::report(format_args!("signal handlers: {error}"));
        return cli::EXIT_OPEN;
    }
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
    let role = aws::role();
    let (instances, volumes) =
        aws::listings(service, &role).expect("config::load accepted the zone's listings");
    let exit = run::serve(
        service,
        || aws::table(service, &role),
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
        aws::listings(service, &aws::role()).expect("config::load accepted the zone's listings");
    process::verdict(service.bounds(), &mut volumes)
}
