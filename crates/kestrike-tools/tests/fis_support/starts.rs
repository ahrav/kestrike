//! [`Starts`], the plane's case starts: each case a test holds names the launch it answers (its words,
//! its added environment and whether it takes the host reservation), and a start whose launch differs
//! stops the case before the case is taken. A start gives the case a copy of the start's log
//! descriptor for its output and is logged with its words, its added environment and whether it
//! passed the host reservation, byte for byte. A start whose words or environment hold a NUL byte,
//! whose program is empty or missing, or whose added environment names a variable with `=` in its
//! name fails with `InvalidInput` before a case is taken, as a real start cannot run it.
//!
//! Where a case sets [`Starts::appends`], a start that hands out a case first appends those bytes to
//! that file, as a case that writes an event the moment it starts does. Where a case names watched
//! paths, each start records whether an entry stood at each of them when the start came, so a case
//! reads what the started case could have found there.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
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
        let started = Started {
            words: launch.words.to_vec(),
            environment: launch.environment.to_vec(),
            reserved: launch.reservation.is_some(),
        };
        self.log.push(started.clone());
        self.stood.push(
            self.watched
                .iter()
                .map(|path| std::fs::symlink_metadata(path).is_ok())
                .collect(),
        );
        let nul = |word: &OsString| word.as_bytes().contains(&0);
        if launch
            .words
            .first()
            .is_none_or(|program| program.is_empty())
            || launch.words.iter().any(nul)
            || launch.environment.iter().any(|(name, value)| {
                nul(name) || name.is_empty() || name.as_bytes().contains(&b'=') || nul(value)
            })
        {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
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
}
