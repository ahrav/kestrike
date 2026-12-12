//! On Linux, receipt replay succeeds silently for an accepted tree; receipt refusals go to stdout, while
//! setup and scratch errors go to stderr. A recorded interrupt takes precedence over both the replay
//! result and any output error: the exit status is 128 plus the signal number.
//!
//! When replay prints refusals, [`completion`] returns the final stdout line with their count.
//! Replay exits with [`UNWRITTEN`] if it cannot write its refusals or error.

pub const NAME: &str = "chaos-receipt-replay";

pub const UNWRITTEN: u8 = 3;

pub const COMPLETE: &str = "replay complete, diagnostics: ";

/// For a replay with `count` refusals, `completion` returns the final stdout line.
pub fn completion(count: usize) -> String {
    format!("{NAME}: {COMPLETE}{count}\n")
}

#[cfg(target_os = "linux")]
pub use replayed::run;

#[cfg(target_os = "linux")]
mod replayed {
    use std::ffi::OsString;
    use std::fs::{File, Metadata};
    use std::io::{self, Write};
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
    use std::path::Path;

    use super::{NAME, UNWRITTEN, completion};
    use crate::chaos_replay::{Stopped, replay};
    use crate::process::{
        INTERRUPT, Interrupt, ignore_file_size_signal, install_handlers, refuse_ignored_sigchld,
    };
    use crate::stream::{SLICE, emit, writable};

    pub fn run(_top: &Path, _args: &[OsString]) -> u8 {
        let ended = ignore_file_size_signal()
            .map_err(|error| format!("SIGXFSZ cannot be ignored: {error}"))
            .and_then(|()| {
                install_handlers().map_err(|error| format!("the signal handlers: {error}"))
            })
            .and_then(|()| {
                refuse_ignored_sigchld().and_then(|()| {
                    let program = started_as()
                        .map_err(|error| format!("this program cannot be named: {error}"))?;
                    let under = std::env::var_os("TMPDIR")
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| OsString::from("/tmp"));
                    let environ: Vec<(OsString, OsString)> = std::env::vars_os().collect();
                    Ok(replay(
                        Path::new("."),
                        Path::new(&under),
                        &environ,
                        &INTERRUPT,
                        &program,
                    ))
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
                let mut text: String = lines
                    .iter()
                    .map(|line| format!("{NAME}: {line}\n"))
                    .collect();
                if !lines.is_empty() {
                    text.push_str(&completion(lines.len()));
                }
                (stdout.as_fd(), text, u8::from(!lines.is_empty()))
            }
        };
        let written = written(stream, &text);
        match INTERRUPT.recorded() {
            Some(signal) => exit_of(signal),
            None if written => code,
            None => UNWRITTEN,
        }
    }

    /// `started_as` names the program each judge starts as: the running image, `/proc/self/exe`,
    /// where this process's first argument holds no slash or names the running image's file, and
    /// otherwise that argument made absolute against the working directory.
    fn started_as() -> io::Result<std::path::PathBuf> {
        use std::os::unix::ffi::OsStrExt as _;
        let image = std::path::PathBuf::from("/proc/self/exe");
        let Some(first) = std::env::args_os()
            .next()
            .filter(|first| first.as_bytes().contains(&b'/'))
        else {
            return Ok(image);
        };
        let named = std::path::absolute(first)?;
        let (running, given) = (std::fs::metadata(&image)?, std::fs::metadata(&named));
        let same =
            given.is_ok_and(|given| (given.dev(), given.ino()) == (running.dev(), running.ino()));
        Ok(if same { image } else { named })
    }

    fn written(stream: BorrowedFd<'_>, text: &str) -> bool {
        if text.is_empty() {
            return true;
        }
        if let Some(pipe) = reopened(stream) {
            return piped(&pipe, text.as_bytes(), &INTERRUPT);
        }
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

    /// The separate file description keeps `O_NONBLOCK` local to the reopened pipe. Where the
    /// inherited description holds `O_DIRECT`, the reopened one gets it too, so its writes are
    /// packets.
    fn reopened(stream: BorrowedFd<'_>) -> Option<File> {
        // SAFETY: `fcntl` with `F_GETFL` takes a descriptor and touches no memory of the caller.
        let flags = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_GETFL) };
        if flags < 0 || flags & libc::O_ACCMODE == libc::O_RDONLY {
            return None;
        }
        let named = File::from(stream.try_clone_to_owned().ok()?)
            .metadata()
            .ok()?;
        if !named.file_type().is_fifo() {
            return None;
        }
        let pipe = File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(format!("/proc/self/fd/{}", stream.as_raw_fd()))
            .ok()?;
        let pipe = same(pipe, &named)?;
        if flags & libc::O_DIRECT != 0 {
            let packets = libc::O_NONBLOCK | libc::O_DIRECT;
            // SAFETY: `fcntl` with `F_SETFL` takes a descriptor and an integer and touches no memory
            // of the caller. `pipe` is the file description this function opened, so the flags of
            // `stream` stay as they are.
            if unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, packets) } != 0 {
                return None;
            }
        }
        Some(pipe)
    }

    fn same(pipe: File, named: &Metadata) -> Option<File> {
        let opened = pipe.metadata().ok()?;
        ((opened.dev(), opened.ino()) == (named.dev(), named.ino())).then_some(pipe)
    }

    /// One nonblocking write of the whole remainder lets the kernel pack the bytes into the pipe's
    /// pages up to the pipe's available capacity.
    fn piped(mut pipe: &File, mut rest: &[u8], interrupt: &Interrupt) -> bool {
        while !rest.is_empty() {
            if interrupt.check().is_err() {
                return false;
            }
            match pipe.write(rest) {
                Ok(0) => return false,
                Ok(count) => rest = &rest[count..],
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if writable(pipe.as_fd(), || interrupt.check()).is_err() {
                        return false;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        true
    }

    /// `signal` is SIGINT, SIGTERM or SIGHUP, so `128 + signal` fits a `u8`.
    fn exit_of(signal: i32) -> u8 {
        u8::try_from(128 + signal).unwrap_or(1)
    }

    #[cfg(test)]
    mod tests {
        use std::io::Read;
        use std::thread;
        use std::time::Duration;

        use super::*;

        #[test]
        fn a_reopened_file_that_is_another_pipe_than_the_stream_is_given_up() {
            let (_first_reader, first) = io::pipe().expect("a pipe");
            let (_second_reader, second) = io::pipe().expect("a pipe");
            let file = |writer: &io::PipeWriter| {
                File::from(std::os::fd::OwnedFd::from(
                    writer.try_clone().expect("a duplicate"),
                ))
            };
            let of = |writer: &io::PipeWriter| file(writer).metadata().expect("the pipe's status");
            assert!(
                same(file(&first), &of(&first)).is_some(),
                "the stream's own pipe is taken"
            );
            assert!(
                same(file(&second), &of(&first)).is_none(),
                "another pipe than the stream's is given up"
            );
            assert!(reopened(first.as_fd()).is_some(), "a pipe is reopened");
        }

        #[test]
        fn the_rest_of_a_text_follows_a_short_write_once_the_reader_takes_bytes() {
            let (mut reader, writer) = io::pipe().expect("a pipe");
            let pipe = reopened(writer.as_fd()).expect("the pipe is reopened");
            let text: Vec<u8> = (0..1 << 20).map(|at| b'a' + (at % 23) as u8).collect();
            let expected = text.clone();
            let taken = thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).expect("the pipe reads");
                bytes
            });
            assert!(
                piped(&pipe, &text, &Interrupt::new()),
                "every byte is written"
            );
            drop(pipe);
            drop(writer);
            assert_eq!(taken.join().expect("the reader ends"), expected);
            let (_reader, writer) = io::pipe().expect("a pipe");
            let pipe = reopened(writer.as_fd()).expect("the pipe is reopened");
            let interrupt = Interrupt::new();
            interrupt.record(libc::SIGTERM);
            assert!(
                !piped(&pipe, &text, &interrupt),
                "a recorded signal ends the write"
            );
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"chaos-receipt-replay: the replay runs on Linux alone\n");
    1
}
