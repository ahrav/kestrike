use std::fmt::Display;
use std::io::{self, Write};
use std::sync::OnceLock;

pub(crate) struct Told(OnceLock<String>);

static STDOUT: Told = Told::new();

impl Told {
    pub(crate) const fn new() -> Self {
        Self(OnceLock::new())
    }

    pub(crate) fn write(
        &self,
        out: &mut dyn Write,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) {
        if let Err(error) = write(out).and_then(|()| out.flush()) {
            let _ = self.0.set(format!("campaign: standard output: {error}"));
        }
    }

    pub(crate) fn line(&self) -> Option<&str> {
        self.0.get().map(String::as_str)
    }
}

/// The stream that takes a command's lines: the process's standard output, locked.
#[cfg(not(test))]
fn lines() -> impl Write {
    io::stdout().lock()
}

/// The stream that takes the lines of a command that a case of the library's test build runs in
/// its own process: the case's captured output. libtest writes its outcome lines to the process's
/// standard output, where a command's line can fall between a case's name and its verdict and
/// leave an outcome that the selection judge does not count.
#[cfg(test)]
fn lines() -> impl Write {
    struct Captured;

    impl Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            print!("{}", String::from_utf8_lossy(bytes));
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    Captured
}

fn emit(write: impl FnOnce(&mut dyn Write) -> io::Result<()>) {
    STDOUT.write(&mut lines(), |out| {
        #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
        crate::sys::stdout_takes_writes()?;
        write(out)
    });
}

pub fn print(write: impl FnOnce(&mut dyn Write) -> io::Result<()>) {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    let _held = crate::sys::hold_output_signal();
    emit(write);
}

pub fn line(text: impl Display) {
    print(|out| writeln!(out, "{text}"));
}

pub fn launch_line(text: impl Display) {
    emit(|out| writeln!(out, "{text}"));
}

pub fn failure() -> Option<&'static str> {
    STDOUT.line()
}

pub fn block_output_signal_through_the_exit_flush() {
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    std::mem::forget(crate::sys::hold_output_signal());
}

#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[path = "output_tests.rs"]
mod captured_tests;

#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
pub(crate) mod tests {
    use std::io::{self, Write};

    use super::Told;

    pub(crate) struct Full;

    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from_raw_os_error(28))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct Unflushed(Vec<u8>);

    impl Write for Unflushed {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::from_raw_os_error(32))
        }
    }

    #[test]
    fn the_first_failed_write_is_kept_as_the_line_that_names_the_stream() {
        let told = Told::new();
        let mut out = Vec::new();
        told.write(&mut out, |out| writeln!(out, "a result"));
        assert_eq!(out, b"a result\n");
        assert_eq!(told.line(), None);
        told.write(&mut Full, |out| writeln!(out, "a result"));
        told.write(&mut Unflushed(Vec::new()), |out| writeln!(out, "a second"));
        assert_eq!(
            told.line(),
            Some("campaign: standard output: No space left on device (os error 28)")
        );
    }

    #[test]
    fn reading_a_kept_failure_leaves_the_threads_signal_mask_as_it_was() {
        super::STDOUT.write(&mut Full, |out| writeln!(out, "a result"));
        let read = std::thread::spawn(|| {
            let before = crate::sys::output_signal_blocked();
            let kept = super::failure().is_some();
            (kept, before, crate::sys::output_signal_blocked())
        });
        let (kept, before, after) = read.join().expect("the thread ends");
        assert!(kept, "the failed write is kept");
        assert_eq!((before.ok(), after.ok()), (Some(false), Some(false)));
    }

    #[test]
    fn a_failed_flush_is_kept_as_a_failed_write() {
        let told = Told::new();
        told.write(&mut Unflushed(Vec::new()), |out| writeln!(out, "a result"));
        assert_eq!(
            told.line(),
            Some("campaign: standard output: Broken pipe (os error 32)")
        );
    }

    #[test]
    fn standard_error_stays_free_while_a_command_prints() {
        let (done, waited) = std::sync::mpsc::channel();
        super::print(|_| {
            let other = std::thread::spawn(move || {
                let taken = io::stderr().lock().write_all(b"");
                let _ = done.send(taken.is_ok());
            });
            let freed = waited.recv_timeout(std::time::Duration::from_secs(5));
            if freed.is_ok() {
                other.join().expect("the thread ends");
            }
            assert_eq!(freed, Ok(true), "standard error is held while printing");
            Ok(())
        });
    }
}
