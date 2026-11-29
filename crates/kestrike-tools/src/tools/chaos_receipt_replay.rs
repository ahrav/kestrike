pub const NAME: &str = "chaos-receipt-replay";

#[cfg(target_os = "linux")]
pub use replayed::run;

#[cfg(target_os = "linux")]
mod replayed {
    use std::ffi::OsString;
    use std::io::{self, Write};
    use std::path::Path;

    use super::NAME;
    use crate::chaos_replay::{Stopped, replay};
    use crate::process::{INTERRUPT, install_handlers, refuse_ignored_sigchld};
    use crate::text::Text;

    pub fn run(_top: &Path, _args: &[OsString]) -> u8 {
        let mut out = io::stdout().lock();
        let mut err = io::stderr().lock();
        let ended = match install_handlers() {
            Err(error) => Err(format!("the signal handlers: {error}")),
            Ok(()) => refuse_ignored_sigchld().map(|()| {
                let under = std::env::var_os("TMPDIR")
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| OsString::from("/tmp"));
                let environ: Vec<(OsString, OsString)> = std::env::vars_os().collect();
                replay(Path::new("."), Path::new(&under), &environ, &INTERRUPT)
            }),
        };
        if let Some(signal) = INTERRUPT.recorded() {
            return exit_of(signal);
        }
        match ended {
            Err(sentence) | Ok(Err(Stopped::Scratch(sentence))) => {
                let _ = writeln!(err, "{NAME}: {sentence}");
                1
            }
            Ok(Err(Stopped::Interrupted(stop))) => exit_of(stop.0),
            Ok(Ok(lines)) => printed(&mut out, &lines),
        }
    }

    fn printed(out: &mut impl Write, lines: &[Text]) -> u8 {
        for line in lines {
            if writeln!(out, "{NAME}: {line}").is_err() {
                return 1;
            }
        }
        match out.flush() {
            Ok(()) => u8::from(!lines.is_empty()),
            Err(_) => 1,
        }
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
