use std::fmt::Display;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct Told(AtomicBool);

static STDOUT: Told = Told::new();

impl Told {
    pub(crate) const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    pub(crate) fn write(
        &self,
        out: &mut dyn Write,
        err: &mut dyn Write,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) {
        if let Err(error) = write(out).and_then(|()| out.flush())
            && !self.0.swap(true, Ordering::Relaxed)
        {
            let _ = writeln!(err, "campaign: standard output: {error}");
        }
    }

    pub(crate) fn status(&self, code: u8) -> u8 {
        if code == 0 && self.0.load(Ordering::Relaxed) {
            4
        } else {
            code
        }
    }
}

pub fn print(write: impl FnOnce(&mut dyn Write) -> io::Result<()>) {
    STDOUT.write(&mut io::stdout().lock(), &mut io::stderr().lock(), write);
}

pub fn line(text: impl Display) {
    print(|out| writeln!(out, "{text}"));
}

pub fn status(code: u8) -> u8 {
    STDOUT.status(code)
}

#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
mod tests {
    use std::io::{self, Write};

    use super::Told;

    struct Full;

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
    fn a_failed_write_is_told_once_and_turns_exit_0_alone_into_4() {
        let told = Told::new();
        let mut err = Vec::new();
        let mut out = Vec::new();
        told.write(&mut out, &mut err, |out| writeln!(out, "a result"));
        assert_eq!(
            (out.as_slice(), err.as_slice()),
            (&b"a result\n"[..], &b""[..])
        );
        for code in [0, 1, 2, 3, 4, 125] {
            assert_eq!(told.status(code), code);
        }
        told.write(&mut Full, &mut err, |out| writeln!(out, "a result"));
        told.write(&mut Full, &mut err, |out| writeln!(out, "a second"));
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "campaign: standard output: No space left on device (os error 28)\n"
        );
        assert_eq!(told.status(0), 4);
        for code in [1, 2, 3, 4, 5, 6, 125] {
            assert_eq!(told.status(code), code);
        }
    }

    #[test]
    fn a_failed_flush_is_told_as_a_failed_write() {
        let told = Told::new();
        let mut err = Vec::new();
        told.write(&mut Unflushed(Vec::new()), &mut err, |out| {
            writeln!(out, "a result")
        });
        assert_eq!(
            String::from_utf8(err).unwrap(),
            "campaign: standard output: Broken pipe (os error 32)\n"
        );
        assert_eq!(told.status(0), 4);
    }
}
