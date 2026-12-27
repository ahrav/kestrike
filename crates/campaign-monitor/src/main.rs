//! `campaign-monitor`: parses the command line, then runs `check` once or
//! the terminal monitor until it quits.

#![cfg_attr(not(test), deny(clippy::print_stdout, clippy::print_stderr))]

use std::io::Write as _;
use std::os::fd::AsFd as _;
use std::process::ExitCode;

use campaign_monitor::check;
use campaign_monitor::cli::{self, Mode, Usage};
use campaign_monitor::tui;

fn complain(text: std::fmt::Arguments<'_>) {
    let _ = std::io::stderr().lock().write_fmt(text);
}

/// The duplicate shares descriptor 1's access mode.
fn standard_output() -> std::io::Result<std::fs::File> {
    let duplicate = std::io::stdout().as_fd().try_clone_to_owned()?;
    Ok(std::fs::File::from(duplicate))
}

fn printed(text: &str) -> std::io::Result<()> {
    let mut out = standard_output()?;
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// Installs an empty handler for SIGXFSZ, for the whole process. A write that the soft file size limit
/// keeps from transferring any byte then fails with `EFBIG`. `execve` resets a caught signal.
fn catch_file_size_signal() {
    extern "C" fn nothing(_signal: libc::c_int) {}
    // SAFETY: all-zero bytes are a valid `sigaction` with an empty mask. The handler is a function with an
    // empty body, which is async-signal-safe. `sigaction` reads the action, which outlives the call, and
    // accepts a null old action.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = nothing as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigaction(libc::SIGXFSZ, &action, std::ptr::null_mut());
    }
}

fn main() -> ExitCode {
    catch_file_size_signal();
    let args: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect();
    let parsed = args
        .map_err(|arg| Usage::Error(format!("argument {arg:?} is not valid UTF-8")))
        .and_then(|args| cli::parse(&args, std::env::var_os("HOME").map(Into::into)));
    let options = match parsed {
        Ok(options) => options,
        Err(Usage::Help) => {
            return match printed(cli::USAGE) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    complain(format_args!("campaign-monitor: standard output: {error}\n"));
                    ExitCode::from(cli::EXIT_OUTPUT)
                }
            };
        }
        Err(Usage::Error(error)) => {
            complain(format_args!(
                "campaign-monitor: {}\n{}",
                check::printable(&error),
                cli::USAGE
            ));
            return ExitCode::from(cli::EXIT_USAGE);
        }
    };
    let mut err = std::io::stderr();
    let mut out = match standard_output() {
        Ok(out) => out,
        Err(error) => {
            complain(format_args!("campaign-monitor: standard output: {error}\n"));
            return ExitCode::from(cli::EXIT_OUTPUT);
        }
    };
    let history = match check::open_history(&options, &mut out, &mut err) {
        Ok(history) => history,
        Err(code) => return ExitCode::from(code),
    };
    if let Mode::Check { .. } = options.mode {
        return ExitCode::from(check::check(&options, history, &mut out, &mut err));
    }
    match tui::run(options, history) {
        Ok(None) => ExitCode::SUCCESS,
        Ok(Some(signal)) => ExitCode::from(u8::try_from(128 + signal).unwrap_or(u8::MAX)),
        Err(error) => {
            complain(format_args!(
                "campaign-monitor: {}\n",
                check::printable(&error.to_string())
            ));
            ExitCode::from(cli::EXIT_TERMINAL)
        }
    }
}
