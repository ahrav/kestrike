pub const NAME: &str = "chaos-receipt-replay";

#[cfg(target_os = "linux")]
pub use replayed::run;

#[cfg(target_os = "linux")]
mod replayed {
    use std::ffi::OsString;
    use std::io;
    use std::os::fd::{AsFd, BorrowedFd};
    use std::path::Path;

    use super::NAME;
    use crate::chaos_replay::{Stopped, replay};
    use crate::process::{
        INTERRUPT, ignore_file_size_signal, install_handlers, refuse_ignored_sigchld,
    };
    use crate::stream::{SLICE, emit, writable};

    pub fn run(_top: &Path, _args: &[OsString]) -> u8 {
        let ended = ignore_file_size_signal()
            .map_err(|error| format!("SIGXFSZ cannot be ignored: {error}"))
            .and_then(|()| {
                install_handlers().map_err(|error| format!("the signal handlers: {error}"))
            })
            .and_then(|()| {
                refuse_ignored_sigchld().map(|()| {
                    let under = std::env::var_os("TMPDIR")
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| OsString::from("/tmp"));
                    let environ: Vec<(OsString, OsString)> = std::env::vars_os().collect();
                    replay(Path::new("."), Path::new(&under), &environ, &INTERRUPT)
                })
            });
        if let Some(signal) = INTERRUPT.recorded() {
            return exit_of(signal);
        }
        let (stdout, stderr) = (io::stdout(), io::stderr());
        let (stream, text, code) = match ended {
            Err(sentence) | Ok(Err(Stopped::Scratch(sentence))) => {
                (stderr.as_fd(), format!("{NAME}: {sentence}\n"), 1)
            }
            Ok(Err(Stopped::Interrupted(stop))) => return exit_of(stop.0),
            Ok(Ok(lines)) => {
                let text: String = lines
                    .iter()
                    .map(|line| format!("{NAME}: {line}\n"))
                    .collect();
                (stdout.as_fd(), text, u8::from(!lines.is_empty()))
            }
        };
        let written = written(stream, &text);
        match INTERRUPT.recorded() {
            Some(signal) => exit_of(signal),
            None if written => code,
            None => 1,
        }
    }

    fn written(stream: BorrowedFd<'_>, text: &str) -> bool {
        let mut rest = text;
        while !rest.is_empty() {
            let mut end = rest.len().min(SLICE);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            let (slice, after) = rest.split_at(end);
            if writable(stream, || INTERRUPT.check()).is_err() || emit(stream, slice).is_err() {
                return false;
            }
            rest = after;
        }
        true
    }

    /// `signal` is SIGINT, SIGTERM or SIGHUP, so `128 + signal` fits a `u8`.
    fn exit_of(signal: i32) -> u8 {
        u8::try_from(128 + signal).unwrap_or(1)
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"chaos-receipt-replay: the replay runs on Linux alone\n");
    1
}
