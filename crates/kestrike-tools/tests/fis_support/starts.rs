//! [`Starts`], the plane's case starts: each case a test holds names the launch it answers (its words,
//! its added environment and whether it takes the host reservation), and a start whose launch differs
//! stops the case before the case is taken. A start gives the case a copy of the start's log
//! descriptor for its output and is logged with its words, its added environment and whether it
//! passed the host reservation, byte for byte. A start refuses before a case is taken by the real
//! start's rules, which [`unlaunchable`] lists: `InvalidInput` for no words, a NUL byte in the words
//! or the added environment, and an added name with `=` behind its first byte; `ENOENT` for an empty
//! program.
//!
//! Where a case sets [`Starts::appends`], a start that hands out a case first appends those bytes to
//! that file, as a case that writes an event the moment it starts does. Where a case names watched
//! paths, each start records whether an entry stood at each of them when the start came, so a case
//! reads what the started case could have found there.
//!
//! [`Starts::close`] is the plane's close of a launch's log: it takes the file by value and drops it,
//! which releases the descriptor once, and then returns the error number a case set as
//! [`Starts::close_fails`], or success where the case set none. The case a start handed out keeps its
//! copy of the log.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;

use kestrike_tools::fis_controller::Launch;

use super::case::Case;
use super::clock::Clock;

/// One start the plane was asked for, or the launch a held case answers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Started {
    pub(crate) words: Vec<OsString>,
    pub(crate) environment: Vec<(OsString, OsString)>,
    pub(crate) reserved: bool,
}

impl Started {
    /// The launch of `words` with `environment` added, with the reservation or without.
    pub(crate) fn of(words: &[&str], environment: &[(&str, &str)], reserved: bool) -> Self {
        Self {
            words: words.iter().map(OsString::from).collect(),
            environment: environment
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .collect(),
            reserved,
        }
    }
}

/// The cases still to hand out, each with the launch it answers, and the starts asked for.
#[derive(Default)]
pub(crate) struct Starts {
    cases: VecDeque<(Case, Started)>,
    pub(crate) log: Vec<Started>,
    /// A file and the bytes each start that hands out a case appends to it.
    pub(crate) appends: Option<(std::path::PathBuf, Vec<u8>)>,
    /// The paths each start looks at.
    pub(crate) watched: Vec<std::path::PathBuf>,
    /// For each start, whether an entry, a link included, stood at each watched path when it came.
    pub(crate) stood: Vec<Vec<bool>>,
    /// The time a start that hands out a case takes on the plane's clock; zero unless a case sets it.
    pub(crate) takes: std::time::Duration,
    pub(crate) bases: Vec<Vec<(OsString, OsString)>>,
    /// The error number [`Starts::close`] returns; none where the close succeeds.
    pub(crate) close_fails: Option<i32>,
    /// The count of logs [`Starts::close`] took.
    pub(crate) closed: usize,
    /// The descriptor number of the log the last start was lent, until a close takes a log.
    lent: Option<RawFd>,
}

impl Starts {
    /// Adds a case on `clock` that the start of `expected` hands out next.
    ///
    /// # Panics
    ///
    /// Where the case reads another clock than the plane's.
    pub(crate) fn hold(&mut self, clock: &Clock, case: Case, expected: Started) {
        assert!(
            case.clock().same(clock),
            "a held case reads the plane's clock"
        );
        self.cases.push_back((case, expected));
    }

    /// The count of cases no start took.
    pub(crate) fn left(&self) -> usize {
        self.cases.len()
    }

    /// Logs the start and hands out the next case held, or fails with `ENOENT` where none is held.
    ///
    /// # Panics
    ///
    /// Where the launch is not the one the next held case answers.
    pub(crate) fn start(&mut self, launch: &Launch<'_>) -> io::Result<Case> {
        self.lent = Some(launch.log.as_raw_fd());
        let started = Started {
            words: launch.words.to_vec(),
            environment: launch.environment.to_vec(),
            reserved: launch.reservation.is_some(),
        };
        self.log.push(started.clone());
        self.bases.push(launch.base.to_vec());
        self.stood.push(
            self.watched
                .iter()
                .map(|path| !super::absent(path))
                .collect(),
        );
        let nul = |word: &OsString| word.as_bytes().contains(&0);
        let replaced = |at: usize, name: &OsString| {
            launch.environment[at + 1..]
                .iter()
                .any(|(later, _)| later == name)
        };
        let given = |at: usize, name: &OsString| {
            launch.base[..at].iter().any(|(earlier, _)| earlier == name)
                || launch.environment.iter().any(|(added, _)| added == name)
        };
        if launch.words.is_empty()
            || launch.words.iter().any(nul)
            || launch
                .environment
                .iter()
                .enumerate()
                .any(|(at, (name, value))| !replaced(at, name) && (nul(name) || nul(value)))
            || launch
                .base
                .iter()
                .enumerate()
                .any(|(at, (name, value))| !given(at, name) && (nul(name) || nul(value)))
        {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        kestrike_tools::environ::check(launch.base)?;
        kestrike_tools::environ::check(launch.environment)?;
        if launch.words[0].is_empty() {
            return Err(io::Error::from_raw_os_error(libc::ENOENT));
        }
        let (_, expected) = self
            .cases
            .front()
            .ok_or_else(|| io::Error::from_raw_os_error(libc::ENOENT))?;
        assert_eq!(
            &started, expected,
            "the held case answers this start's launch"
        );
        let (case, _) = self.cases.pop_front().expect("a case is held");
        if let Some((path, bytes)) = &self.appends {
            super::clock::append(path, bytes)?;
        }
        case.attach(launch.log.try_clone()?);
        Ok(case)
    }

    /// Drops `log`, counts it, and returns the error of [`Starts::close_fails`] where a case set
    /// one. The file is owned here, so its descriptor is released once whatever the close returns.
    ///
    /// # Panics
    ///
    /// Where a start came first and `log` is another file than the one that start was lent. The
    /// lender holds its file open from the start to this close, so an equal number names that file.
    pub(crate) fn close(&mut self, log: File) -> io::Result<()> {
        if let Some(lent) = self.lent.take() {
            assert_eq!(
                log.as_raw_fd(),
                lent,
                "the close takes the log the start before it was lent"
            );
        }
        drop(log);
        self.closed += 1;
        match self.close_fails {
            Some(number) => Err(io::Error::from_raw_os_error(number)),
            None => Ok(()),
        }
    }
}

/// What a start of one row of [`unlaunchable`] gives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Gives {
    /// The start runs the program.
    Starts,
    /// The start fails with this kind, before any program runs.
    Kind(io::ErrorKind),
    /// The start fails with this error number, and no program runs.
    Errno(i32),
}

/// One launch a start is asked for: its name, its words, its added environment and what a start gives.
pub(crate) type Row = (
    &'static str,
    Vec<OsString>,
    Vec<(OsString, OsString)>,
    Gives,
);

/// The launches the fake start and the real start refuse alike, with the control that starts:
/// `program` is the words of a launch that runs.
pub(crate) fn unlaunchable(program: &[OsString]) -> Vec<Row> {
    let pair = |name: &[u8], value: &[u8]| {
        use std::os::unix::ffi::OsStringExt;
        (
            OsString::from_vec(name.to_vec()),
            OsString::from_vec(value.to_vec()),
        )
    };
    let mut nul_word = program.to_vec();
    nul_word.push(OsString::from("a\0b"));
    vec![
        (
            "no words",
            Vec::new(),
            Vec::new(),
            Gives::Kind(io::ErrorKind::InvalidInput),
        ),
        (
            "an empty program",
            vec![OsString::new()],
            Vec::new(),
            Gives::Errno(libc::ENOENT),
        ),
        (
            "a NUL in a word",
            nul_word,
            Vec::new(),
            Gives::Kind(io::ErrorKind::InvalidInput),
        ),
        (
            "an added name with = behind its first byte",
            program.to_vec(),
            vec![pair(b"BAD=KEY", b"v")],
            Gives::Kind(io::ErrorKind::InvalidInput),
        ),
        (
            "a NUL in an added value",
            program.to_vec(),
            vec![pair(b"GOOD", b"v\0w")],
            Gives::Kind(io::ErrorKind::InvalidInput),
        ),
        (
            "a NUL in an added value that a later entry of its name replaces",
            program.to_vec(),
            vec![pair(b"GOOD", b"v\0w"), pair(b"GOOD", b"v")],
            Gives::Starts,
        ),
        (
            "an empty added name",
            program.to_vec(),
            vec![pair(b"", b"v")],
            Gives::Starts,
        ),
        (
            "the control",
            program.to_vec(),
            vec![pair(b"GOOD", b"v")],
            Gives::Starts,
        ),
    ]
}

pub(crate) type BaseRow = (&'static str, Vec<(OsString, OsString)>, bool);

pub(crate) fn added() -> Vec<(OsString, OsString)> {
    vec![(
        OsString::from("KESTRIKE_FIS_STARTED"),
        OsString::from("mark"),
    )]
}

pub(crate) fn bases() -> Vec<BaseRow> {
    let pair = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
    vec![
        (
            "a base name with = behind its first byte",
            vec![pair("BAD=KEY", "v")],
            false,
        ),
        (
            "a NUL in a base value the case gets",
            vec![pair("GOOD", "v\0w")],
            false,
        ),
        (
            "a NUL in a base value an earlier entry of its name hides",
            vec![pair("GOOD", "v"), pair("GOOD", "v\0w")],
            true,
        ),
        (
            "a NUL in a base value an added variable replaces",
            vec![pair("KESTRIKE_FIS_STARTED", "sta\0le")],
            true,
        ),
    ]
}
