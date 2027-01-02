//! The `kestrike-reconciler` binary: parses the command line and runs one command, exiting with one of `cli`'s
//! codes.
//!
//! `run` constructs the store table and the EC2 zone listings from `kestrike_aws` ([`aws`]) and hands them to
//! `run::serve`. The run sends only `DescribeTable`, `GetItem`, `DescribeVolumes`, `DescribeVolumeStatus` and
//! `DescribeInstanceStatus`.
//!
//! `verdict` loads its configuration with `config::load_unguarded`, constructs the zone listings, which sends no
//! request, and hands `process::verdict` the zone's bounds and the volume listing, and nothing else; that function runs the command over the boot clock and standard
//! output and returns its exit code. It sends only `DescribeVolumes` and `DescribeVolumeStatus`, and it opens
//! neither the state directory nor the store table. Cases run `process::verdict` over a volume listing of their
//! own, in a process of its own; no case runs `fn verdict` here, whose listing calls the provider.
//!
//! `format-set` loads no configuration: it prints the format set this program's build declares through
//! `kestrike::failover::rollout::print::word`, reads no file a configuration names, and sends no request.
//!
//! `sealed` and `report` are functions of the library (`viewers`): each loads its configuration with
//! `config::load_unguarded`, prints its own lines and returns its exit code, so the dispatch hands each its
//! words and ends with what it returns. Neither takes a file lock or a lock of the state directory, writes a
//! file or sends a request.
//!
//! `running-file` is a function of the library as well (`running_file`): the dispatch hands it the kept paths
//! of the command line and the function that asks the service manager, and ends with what it returns. It loads
//! no configuration, opens neither the state directory nor the store table, takes no lock, writes no file and
//! sends no request, and `/usr/bin/systemctl` is the one program it starts.
//!
//! `builds-enter`, `builds-origin` and `builds-capture` are functions of the library (`builds`): each loads its
//! configuration with `config::load_unguarded`, and the dispatch hands it the store table it opened, or the
//! error of that open, and ends with what it returns. None opens the state directory or calls EC2.
//! `builds-enter` sends `DescribeTable`, one `PutItem` and one `GetItem`; `builds-origin` sends `DescribeTable`,
//! `Scan` for each page of the table's keys and then at most two `PutItem`, each with its `GetItem`;
//! `builds-capture` sends `DescribeTable`, `Scan` for each page and `GetItem` for each build entry, and no
//! write. Cases run the three functions over a table of their own; no case runs the three functions here, whose
//! table calls the provider.

use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;

use kestrike::failover::report::status::SCHEMA;
use kestrike::failover::rollout::{Family, Versions, print};
use kestrike::storage::store::{UnreadFormat, Watermark};
use kestrike::version::{self, Access, Format};
use kestrike_reconciler::aws;
use kestrike_reconciler::check::{self, Refused, Words};
use kestrike_reconciler::cli::{self, Command};
use kestrike_reconciler::config::{self, GuardError, Service};
use kestrike_reconciler::file;
use kestrike_reconciler::install::{self, Order, Real, Stopped};
use kestrike_reconciler::process;
use kestrike_reconciler::run::{self, Exit};
use kestrike_reconciler::signal;
use kestrike_reconciler::state::{LockedState, StateError};
use kestrike_reconciler::{base, builds, directory, running_file, status, viewers};

const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

const FORMATS: [Format; 11] = [
    Format::Family(Family::ShardRecord, Access::Reads),
    Format::Family(Family::VolumeRecord, Access::Reads),
    Format::Family(Family::Census, Access::Reads),
    Format::Family(Family::Receipt, Access::Reads),
    Format::Family(Family::Watermark, Access::Both),
    Format::Family(Family::AttachmentEra, Access::Reads),
    Format::Family(Family::Report, Access::Reads),
    Format::Own(
        "configuration",
        Versions::one(config::FORMAT),
        Access::Reads,
    ),
    Format::Own(
        "directory",
        Versions::both(directory::READS.0, directory::READS.1),
        Access::Reads,
    ),
    Format::Own(
        status::JSON,
        Versions {
            reads: (base::HELD, status::FORMAT),
            writes: (status::FORMAT, status::FORMAT),
        },
        Access::Both,
    ),
    Format::Own(status::SEALED, Versions::one(SCHEMA as u32), Access::Writes),
];

fn main() -> ExitCode {
    if let Err(error) = kestrike::soak::limits_as_errors() {
        cli::report(format_args!("signal handlers: {error}"));
        return ExitCode::from(cli::EXIT_OPEN);
    }
    let bounded = match kestrike::soak::core_bounded() {
        Ok(bounded) => bounded,
        Err(error) => {
            cli::report(format_args!("core limit: {error}"));
            return ExitCode::from(cli::EXIT_OPEN);
        }
    };
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    if version::asked(&words) || words.first().is_some_and(|word| word == "version") {
        return ExitCode::from(version::answer("kestrike-reconciler", REVISION, &FORMATS));
    }
    let args: Result<Vec<String>, _> = words.into_iter().map(OsString::into_string).collect();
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
    if !bounded && matches!(command, Command::Run { .. }) {
        cli::report(format_args!("core limit: {}", kestrike::soak::CORE_AT_ZERO));
    }
    type Load = fn(&Path) -> Result<Service, config::ConfigError>;
    let (config, load, serve): (_, Load, fn(&Service) -> u8) = match command {
        Command::Check {
            config,
            candidate,
            words,
        } => return ExitCode::from(check(&config, &candidate, &words)),
        Command::Install {
            config,
            candidate,
            sha256,
            lock,
            directory,
            words,
        } => {
            let order = Order {
                config: &config,
                candidate: &candidate,
                sha256: &sha256,
                lock: &lock,
                directory: &directory,
                words: &words,
            };
            return ExitCode::from(install(&order));
        }
        Command::FormatSet => return ExitCode::from(print::word("kestrike-reconciler")),
        Command::Sealed { config, field } => {
            return ExitCode::from(viewers::sealed(&config, field.as_ref()));
        }
        Command::Report { config, file } => return ExitCode::from(viewers::report(&config, &file)),
        Command::RunningFile { kept } => {
            return ExitCode::from(running_file::word(&kept, running_file::manager));
        }
        Command::Init { config } => (config, config::load, init),
        Command::Run { config } => (config, config::load, run),
        Command::Verdict { config } => (config, config::load_unguarded, verdict),
        Command::BuildsEnter { config } => (config, config::load_unguarded, builds_enter),
        Command::BuildsOrigin { config } => (config, config::load_unguarded, builds_origin),
        Command::BuildsCapture { config } => (config, config::load_unguarded, builds_capture),
        Command::Marks { file } => return ExitCode::from(marks(&file)),
        Command::Help => return ExitCode::from(help()),
    };
    let service = match load(&config) {
        Ok(service) => service,
        Err(error) => {
            cli::report(format_args!("{}: {error}", config.display()));
            return ExitCode::from(cli::EXIT_CONFIG);
        }
    };
    ExitCode::from(serve(&service))
}

fn help() -> u8 {
    let text = format!(
        "{}guide: {} (in the source repository)\n",
        cli::USAGE,
        cli::GUIDE
    );
    let written = cli::print(text.as_bytes());
    match written {
        Ok(()) => cli::EXIT_OK,
        Err(error) => {
            cli::report(format_args!("the help text: {error}"));
            cli::EXIT_OPEN
        }
    }
}

fn marks(file: &Path) -> u8 {
    let shown = file.display();
    let read = file::read(file, Watermark::FILE_MAX, file::Access::Readable);
    let listed = read.map_err(|error| error.to_string()).and_then(|bytes| {
        Watermark::listed(&bytes).map_err(|error| match UnreadFormat::of(&error) {
            Some(cause) => format!("{cause}; run the binary that wrote it"),
            None => "does not decode as a watermark".to_owned(),
        })
    });
    let lines = match listed {
        Ok(lines) => lines,
        Err(refused) => {
            cli::report(format_args!("file {shown}: {refused}"));
            return cli::EXIT_CONFIG;
        }
    };
    match cli::print((lines.join("\n") + "\n").as_bytes()) {
        Ok(()) => cli::EXIT_OK,
        Err(error) => {
            cli::report(format_args!("file {shown}: the marks: {error}"));
            cli::EXIT_OPEN
        }
    }
}

fn check(config: &Path, candidate: &Path, words: &Words) -> u8 {
    let shown = candidate.display();
    match check::check(config, candidate, words) {
        Ok(checked) => {
            let named = format!("kestrike-reconciler: candidate {shown}: ");
            let outside: String = (checked.outside.iter())
                .map(|line| format!("{named}{line}\n"))
                .collect();
            let report = format!(
                "{named}{checked}\n{outside}{named}SHA-256 of its bytes {}\n",
                checked.digest
            );
            cli::reported(report.as_bytes(), cli::EXIT_OK, format_args!(""))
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

fn install(order: &Order<'_>) -> u8 {
    let shown = order.candidate.display();
    match install::install(order, &mut Real) {
        Ok(installed) => {
            let report = format!(
                "kestrike-reconciler: candidate {shown}: {}\nkestrike-reconciler: candidate {shown}: {installed}\n",
                installed.checked
            );
            let stands = format_args!("; candidate {shown}: {installed}");
            cli::reported(report.as_bytes(), cli::EXIT_OK, stands)
        }
        Err(Stopped::Refused(None, Refused::Config(error))) => {
            cli::report(format_args!("{}: {error}", order.config.display()));
            cli::EXIT_CONFIG
        }
        Err(stopped) => {
            cli::report(format_args!("candidate {shown}: {stopped}"));
            stopped.code()
        }
    }
}

fn init(service: &Service) -> u8 {
    let locked = LockedState::create(service.state());
    match locked
        .as_ref()
        .map_or(Ok(()), |locked| service.outside(locked))
    {
        Ok(()) => {}
        Err(GuardError::Input(refused)) => {
            cli::report(format_args!("{refused}"));
            return cli::EXIT_CONFIG;
        }
        Err(GuardError::State(error)) => {
            refused_state(service, &error);
            return cli::EXIT_STATE;
        }
    }
    let mut removed = Vec::new();
    let ended = locked
        .and_then(|locked| locked.swept_into(&mut removed))
        .and_then(|state| state.init());
    for line in &removed {
        cli::report(format_args!("{}", line.located(service.state(), "")));
    }
    match ended {
        Ok(()) => {
            let recorded = format!(
                "recorded the empty watermark in {}",
                service.state().display()
            );
            let report = format!(
                "kestrike-reconciler: {recorded}\nkestrike-reconciler: {}\n",
                service.opening()
            );
            cli::reported(
                report.as_bytes(),
                cli::EXIT_OK,
                format_args!("; {recorded}"),
            )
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
    let table = || aws::table(service).map(|(table, faults)| (table, move || faults.take()));
    let exit = run::serve(
        service,
        table,
        instances,
        volumes,
        signal::boot_us,
        run::wall_us,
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

/// The store table of `service`, opened for a word of `builds`, which reports no call faults to a tick.
fn opened(service: &Service) -> Result<aws::StoreTable, String> {
    aws::table(service).map(|(table, _)| table)
}

fn builds_enter(service: &Service) -> u8 {
    builds::enter_word(service, opened(service))
}

fn builds_origin(service: &Service) -> u8 {
    builds::origin_word(service, opened(service))
}

fn builds_capture(service: &Service) -> u8 {
    builds::capture_word(service, opened(service))
}
