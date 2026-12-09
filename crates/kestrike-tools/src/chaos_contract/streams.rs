//! The validator writes through its two standard streams as the frozen script's interpreter,
//! Python 3.9, writes through `sys.stdout` and `sys.stderr`: a stream whose descriptor was closed
//! when the process started is `None`, the interpreter flushes any remaining buffered output at
//! exit, and a failed flush at that exit gives the exit status 120.

use std::io::{self, Write};

use crate::chaos_contract::locale::{self, Handler};
use crate::chaos_contract::python_text;
use crate::chaos_contract::reads::Refusal;
use crate::json::Text;
use crate::text::text;

/// The bytes Python's text layer holds before it passes them to the stream's buffer, and the size of
/// that buffer where the descriptor names no block size.
pub const CHUNK: usize = 8192;

/// The words Python raises where the script writes through a stream it holds as `None`.
pub(super) const ABSENT: &str = "AttributeError: 'NoneType' object has no attribute 'write'";

/// `system` gives the class and the words Python prints for `error` on standard output: the
/// buffered writer's own `BlockingIOError` for a write that would block, and the system's error
/// for each other failure.
fn system(error: &io::Error) -> String {
    if error.kind() == io::ErrorKind::WouldBlock {
        return format!(
            "BlockingIOError: [Errno {}] write could not complete without blocking",
            libc::EAGAIN
        );
    }
    python_text::system(error, None).line().to_string()
}

pub(super) fn reported(err: &mut dyn Write, bytes: &[u8], code: u8) -> u8 {
    match err.write_all(bytes).and_then(|()| err.flush()) {
        Ok(()) => code,
        Err(_) => 120,
    }
}

/// The two standard streams as the script's interpreter holds them at its start.
pub struct Streams<'a> {
    /// Standard output, and `None` where descriptor 1 was closed when the process started. Each
    /// call of `write` on it is one write on the descriptor, which may take a part of the bytes.
    pub out: Option<&'a mut dyn Write>,
    /// Standard error, and `None` where descriptor 2 was closed when the process started.
    pub err: Option<&'a mut dyn Write>,
    /// The block size the status of standard output names, the size of its buffer in the
    /// interpreter; [`CHUNK`] where the status names none above 1.
    pub block: usize,
    /// Whether standard output was a terminal when the process started. The interpreter then
    /// flushes each text that holds a line feed or a carriage return as the script writes it.
    pub lines: bool,
}

/// `Standard` writes through [`Streams`] as Python 3.9 does. Its text layer holds the bytes of
/// standard output in `pending`. [`Standard::pass`] can write directly to the descriptor and
/// stores the remainder in `buffer`, the interpreter's buffer of `block` bytes.
/// [`Standard::finish`] flushes both twice, as the interpreter does when the script ends and again
/// when it exits.
pub(super) struct Standard<'a> {
    streams: Streams<'a>,
    /// The handler of `sys.stdout`: [`Handler::Escape`] where the interpreter runs in the C
    /// locale or under a locale named `C.UTF-8`, `C.utf8` or `UTF-8`, and [`Handler::Strict`]
    /// under each other locale.
    handler: Handler,
    pending: Vec<u8>,
    buffer: Vec<u8>,
}

impl<'a> Standard<'a> {
    pub(super) fn new(streams: Streams<'a>) -> Self {
        Self {
            streams,
            handler: Handler::Strict,
            pending: Vec::new(),
            buffer: Vec::new(),
        }
    }

    pub(super) fn handled(mut self, handler: Handler) -> Self {
        self.handler = handler;
        self
    }

    pub(super) fn closed(&self) -> bool {
        self.streams.out.is_none()
    }

    /// `raw` returns `Ok(bytes.len())` when `out` is `None`. Otherwise it returns the count or the
    /// error of one `write` of `out`, treating a zero count for nonempty input as `WriteZero`. It
    /// repeats a write a signal interrupted.
    fn raw(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(out) = self.streams.out.as_mut() else {
            return Ok(bytes.len());
        };
        loop {
            match out.write(bytes) {
                Ok(0) if !bytes.is_empty() => return Err(io::ErrorKind::WriteZero.into()),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                other => return other,
            }
        }
    }

    /// `drain` writes the buffer to the descriptor. A failed write leaves the bytes not yet
    /// written in the buffer.
    fn drain(&mut self) -> io::Result<()> {
        while !self.buffer.is_empty() {
            let held = std::mem::take(&mut self.buffer);
            let result = self.raw(&held);
            let wrote = *result.as_ref().unwrap_or(&0);
            self.buffer = held[wrote.min(held.len())..].to_vec();
            result?;
        }
        Ok(())
    }

    /// `pass` hands the text layer's bytes to the buffer. Bytes that fit the buffer's free space
    /// join it. Otherwise `pass` drains the buffer, then writes from the bytes while more than
    /// `block` of them remain, and the remainder joins the buffer. A failed write drops the bytes
    /// of the text layer that were not written. A write that would block is the exception: as
    /// Python's buffered writer does, `pass` keeps the bytes that fit the buffer's free space
    /// behind a blocked drain, returning `Ok` where all of them fit, and keeps the next `block`
    /// bytes behind a blocked direct write.
    fn pass(&mut self) -> io::Result<()> {
        let bytes = std::mem::take(&mut self.pending);
        let block = self.streams.block.max(1);
        if bytes.len() <= block.saturating_sub(self.buffer.len()) {
            self.buffer.extend_from_slice(&bytes);
            return Ok(());
        }
        if let Err(error) = self.drain() {
            if error.kind() != io::ErrorKind::WouldBlock {
                return Err(error);
            }
            let free = block.saturating_sub(self.buffer.len()).min(bytes.len());
            self.buffer.extend_from_slice(&bytes[..free]);
            return if free == bytes.len() {
                Ok(())
            } else {
                Err(error)
            };
        }
        let mut rest = bytes.as_slice();
        while rest.len() > block {
            match self.raw(rest) {
                Ok(wrote) => rest = &rest[wrote.min(rest.len())..],
                Err(error) => {
                    if error.kind() == io::ErrorKind::WouldBlock {
                        self.buffer.extend_from_slice(&rest[..block]);
                    }
                    return Err(error);
                }
            }
        }
        self.buffer.extend_from_slice(rest);
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.pass()?;
        self.drain()?;
        match self.streams.out.as_mut() {
            Some(out) => out.flush(),
            None => Ok(()),
        }
    }

    /// `put` is the script's write of `bytes` through `sys.stdout`. It passes nonempty `pending`
    /// before appending `bytes` if their combined length exceeds [`CHUNK`]. After appending, `put`
    /// passes `pending` if its length reaches [`CHUNK`]. With `lines` set, `put` flushes after
    /// appending `bytes` that hold a line feed or a carriage return.
    ///
    /// # Errors
    ///
    /// `put` refuses with [`ABSENT`] where standard output is `None`, and with the system's error
    /// if a descriptor write fails.
    pub(super) fn put(&mut self, bytes: &[u8]) -> Result<(), Refusal> {
        if self.streams.out.is_none() {
            return Err(Refusal::failed(Text::from(ABSENT)));
        }
        let failed = |error: io::Error| Refusal::failed(Text::from(system(&error)));
        if !self.pending.is_empty() && self.pending.len().saturating_add(bytes.len()) > CHUNK {
            self.pass().map_err(failed)?;
        }
        self.pending.extend_from_slice(bytes);
        if self.streams.lines && bytes.iter().any(|byte| matches!(byte, b'\n' | b'\r')) {
            return self.flush().map_err(failed);
        }
        if self.pending.len() >= CHUNK {
            self.pass().map_err(failed)?;
        }
        Ok(())
    }

    /// `write` is the script's write of `text` through `sys.stdout`: [`Standard::put`] of the
    /// bytes the process's codec gives `text` under the stream's handler.
    ///
    /// # Errors
    ///
    /// `write` refuses with [`ABSENT`] where standard output is `None`, with the codec's
    /// `UnicodeEncodeError` for unencodable text (leaving the stream unchanged), and with the
    /// refusals of [`Standard::put`].
    pub(super) fn write(&mut self, text: &Text) -> Result<(), Refusal> {
        if self.streams.out.is_none() {
            return Err(Refusal::failed(Text::from(ABSENT)));
        }
        let bytes = locale::process()
            .encode(text, self.handler)
            .map_err(|raised| Refusal::raised_by(&raised))?;
        self.put(&bytes)
    }

    /// `say` is the script's write of `bytes` through `sys.stderr`, and gives `code`, or 120 where
    /// either `write_all` or `flush` fails.
    ///
    /// # Errors
    ///
    /// `say` refuses with [`ABSENT`] where standard error is `None`.
    pub(super) fn say(&mut self, bytes: &[u8], code: u8) -> Result<u8, Refusal> {
        match self.streams.err.as_mut() {
            Some(err) => Ok(reported(*err, bytes, code)),
            None => Err(Refusal::failed(Text::from(ABSENT))),
        }
    }

    /// # Errors
    ///
    /// `tell` returns an [`ABSENT`] refusal when standard error is `None`.
    pub(super) fn tell(&mut self, text: &Text, code: u8) -> Result<u8, Refusal> {
        self.say(&locale::backslashed(text), code)
    }

    /// `print` is the script's `print(text, file=sys.stderr)`: on standard error, on standard
    /// output where standard error is `None`, and nowhere where both are. It gives `code`, 120
    /// where `write_all` or `flush` on standard error fails, and 1, the exit status for an
    /// unhandled exception, where [`Standard::write`] on standard output fails.
    pub(super) fn print(&mut self, text: &Text, code: u8) -> u8 {
        match self.streams.err.as_mut() {
            Some(err) => reported(*err, &locale::backslashed(text), code),
            None if self.streams.out.is_some() => self.write(text).map_or(1, |()| code),
            None => code,
        }
    }

    /// `refuse` prints the line of `refusal` as [`Standard::print`] does. On standard output the
    /// script's `print` makes two writes, the line and then its line feed, and stops at the
    /// first that fails. A failed write of a refusal the script raises inside `main` is an
    /// exception its handler takes: `refuse` prints the `decided nothing` line of that failure
    /// the same way and gives 2. A failed write of a `decided nothing` line, the handler's own
    /// print, gives 1.
    pub(super) fn refuse(&mut self, refusal: &Refusal) -> u8 {
        if self.streams.err.is_some() || self.streams.out.is_none() {
            return self.print(&text!(refusal.line(), "\n"), 2);
        }
        let end = Text::from("\n");
        match self.write(refusal.line()).and_then(|()| self.write(&end)) {
            Ok(()) => 2,
            Err(_) if refusal.raised().is_some() => 1,
            Err(failed) => {
                let printed = self.write(failed.line()).and_then(|()| self.write(&end));
                printed.map_or(1, |()| 2)
            }
        }
    }

    /// `finish` flushes standard output twice, as the interpreter does at the script's end and at
    /// its exit. `finish` ignores an error of the first flush. If the second flush fails, `finish`
    /// returns 120 and attempts to report the error when standard error is present. Otherwise it
    /// returns `code`.
    pub(super) fn finish(mut self, code: u8) -> u8 {
        let _ = self.flush();
        let Err(error) = self.flush() else {
            return code;
        };
        let ignored = format!(
            "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' encoding='{}'>\n{}\n",
            locale::process().stream(),
            system(&error)
        );
        if let Some(err) = self.streams.err.as_mut() {
            let _ = reported(*err, ignored.as_bytes(), 120);
        }
        120
    }
}

#[cfg(test)]
#[path = "streams_tests.rs"]
mod tests;
