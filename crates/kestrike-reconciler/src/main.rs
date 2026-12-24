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
//! `build` loads no configuration: it prints this program's own build through
//! `kestrike::failover::rollout::print::word`, reads no file a configuration names, and sends no request.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use kestrike_reconciler::aws;
use kestrike_reconciler::check::{self, Refused};
use kestrike_reconciler::cli::{self, Command};
use kestrike_reconciler::config::{self, Service};
use kestrike_reconciler::process;
use kestrike_reconciler::run::{self, Exit};
use kestrike_reconciler::signal;
use kestrike_reconciler::state::LockedState;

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
            // The report of a refused command line goes out behind the file size limit's signal taken as a write's
            // error, so a standard error at that limit changes no exit code, as one that takes no byte changes
            // none.
            if kestrike::soak::limits_as_errors().is_ok() {
                cli::report(format_args!("{error}\n{}", cli::USAGE.trim_end()));
            }
            return ExitCode::from(cli::EXIT_CONFIG);
        }
    };
    let (config, serve): (_, fn(&Service) -> u8) = match command {
        Command::Check {
            config,
            candidate,
            prior,
        } => return ExitCode::from(check(&config, &candidate, prior.as_deref())),
        Command::Build => return ExitCode::from(kestrike::failover::rollout::print::word()),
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

fn init(service: &Service) -> u8 {
    if let Err(error) = kestrike::soak::limits_as_errors() {
        cli::report(format_args!("signal handlers: {error}"));
        return cli::EXIT_OPEN;
    }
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

fn verdict(service: &Service) -> u8 {
    let (_, mut volumes) =
        aws::listings(service).expect("config::load accepted the zone's listings");
    process::verdict(service.bounds(), &mut volumes)
}
