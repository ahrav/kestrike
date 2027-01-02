//! A successful open establishes that the entry existed at open time. A subsequent `NotFound` from the
//! descriptor therefore reports a read failure. [`Opened::read`] wraps `NotFound` in an `Other` error carrying
//! [`BehindOpen`]. [`first_bytes`] is the one bounded read of an opened file's start.

use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::Path;

/// `Named` identifies the opened object by the name used to open it, and `Descriptor` by the number of its
/// descriptor.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Opened<'a> {
    Named(&'a OsStr),
    Descriptor(&'a File),
}

impl fmt::Display for Opened<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(name) => write!(f, "{}", Path::new(name).display()),
            Self::Descriptor(file) => write!(f, "descriptor {}", file.as_raw_fd()),
        }
    }
}

#[derive(Debug)]
pub(crate) struct BehindOpen {
    /// The caller's name for the failed operation.
    pub(crate) operation: &'static str,
    pub(crate) opened: String,
    pub(crate) source: io::Error,
}

impl fmt::Display for BehindOpen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            operation,
            opened,
            source,
        } = self;
        write!(f, "{operation} of {opened} behind its open: {source}")
    }
}

impl std::error::Error for BehindOpen {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

impl BehindOpen {
    #[cfg(test)]
    pub(crate) fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }
}

/// `Some(errno)` makes [`Opened::read`] return the scripted call failure through its usual error handling.
#[cfg(test)]
pub(crate) type Reader = Box<dyn FnMut(&'static str, &Opened<'_>) -> Option<i32>>;

#[cfg(test)]
thread_local! {
    pub(crate) static STAND_IN_READ: std::cell::RefCell<Option<Reader>> =
        const { std::cell::RefCell::new(None) };
}

impl Opened<'_> {
    /// # Errors
    ///
    /// `read` wraps `NotFound` in an `Other` error carrying [`BehindOpen`] and returns all other errors
    /// unchanged.
    pub(crate) fn read<T>(
        self,
        operation: &'static str,
        call: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<T> {
        #[cfg(test)]
        let scripted = STAND_IN_READ
            .with_borrow_mut(|reader| reader.as_mut().and_then(|ask| ask(operation, &self)));
        #[cfg(not(test))]
        let scripted: Option<i32> = None;
        let read = match scripted {
            Some(errno) => Err(io::Error::from_raw_os_error(errno)),
            None => call(),
        };
        read.map_err(|source| match source.kind() {
            io::ErrorKind::NotFound => io::Error::other(BehindOpen {
                operation,
                opened: self.to_string(),
                source,
            }),
            _ => source,
        })
    }
}

/// The first bytes of `file`, `bound` of them at most, read from its start whatever its offset: the reads
/// go on until they hold the bound or reach the file's end, since one read may return fewer bytes than
/// stand.
///
/// # Errors
///
/// The error of a read, other than an interruption, behind which the read is made again.
pub(crate) fn first_bytes(file: &File, bound: usize) -> io::Result<Vec<u8>> {
    let mut first = vec![0; bound];
    let mut held = 0;
    while held < bound {
        match file.read_at(&mut first[held..], held as u64) {
            Ok(0) => break,
            Ok(read) => held += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    first.truncate(held);
    Ok(first)
}
