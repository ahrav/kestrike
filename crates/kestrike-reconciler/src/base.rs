//! `--prior` names a copy of the directory that the zone's running loop holds. This module reads the
//! `status.json` in the state directory and decides whether the loop that wrote it holds that copy.
//!
//! HELD-BASE: [`Document::takes`] passes the copy only where all of these hold. The document is of a format
//! from [`HELD`] to [`status::FORMAT`], of the configuration's zone and of its directory file. Its tick started at most
//! [`PERIODS`] tick periods before the caller's reading of the wall clock and not after it. Its
//! `directory_read` is a refusal of the bytes at the directory file. Its `directory_held` states the SHA-256 of
//! the copy's bytes. The loop compares its next read of the directory file with the directory it holds, so a
//! repair that passes is judged against the same content.
//!
//! NO-DOCUMENT-TEXT: an [`Unbased`] prints numbers of the document, an outcome word of [`Outcome`], and digests
//! that [`read`] checked to be 64 lowercase hexadecimal digits. It prints no other text of the file.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use kestrike::failover::loss::Health;
use kestrike::failover::report::status::{ZonePart, health_at};
use serde::{Deserialize, Deserializer};

use crate::config::Target;
use crate::file::{self, Access, FileError};
use crate::status::{self, KeptRefusal};

/// The first format of `status.json` that states `directory_held` and a refusal's `sha256`.
pub const HELD: u32 = 14;

/// A document whose tick started more than this many tick periods before the reading is late.
pub const PERIODS: u64 = 3;

/// Maximum `status.json` size in bytes.
const LIMIT: u64 = 64 << 20;

#[derive(Deserialize)]
struct File {
    zone: u16,
    observed_at_us: u64,
    run: Run,
    directory_read: Option<Read>,
    directory_held: Option<Held>,
    #[serde(default, deserialize_with = "stated")]
    directory_refused: Option<Option<KeptRefusal>>,
    #[serde(default)]
    part: Counts,
}

/// `Some(None)` is a member that reads `null`; `None` is left to an absent one.
fn stated<'de, D: Deserializer<'de>>(member: D) -> Result<Option<Option<KeptRefusal>>, D::Error> {
    Option::deserialize(member).map(Some)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct Counts {
    pub volumes: Lost,
    pub stale_serving: u32,
    pub stale_oldest_us: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct Lost {
    pub lost: u32,
}

#[derive(Deserialize)]
struct Run {
    directory: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Read {
    outcome: String,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    succession: Option<String>,
}

#[derive(Deserialize)]
struct Held {
    version: u64,
    sha256: String,
}

/// `directory_read` records the tick's outcome for the configured directory file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Admitted,
    Refused,
    Unread,
    /// `Unstated` represents a `null` `directory_read`.
    Unstated,
}

impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Self::Admitted => "`admitted`",
            Self::Refused => "`refused`",
            Self::Unread => "`unread`",
            Self::Unstated => "no outcome",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub path: PathBuf,
    pub observed_at_us: u64,
    pub outcome: Outcome,
    /// A refusal states the SHA-256 of the bytes its tick read, and `None` for a refusal ahead of the read.
    pub read: Option<String>,
    pub succession: Option<String>,
    /// The version and the SHA-256 of `directory_held`.
    pub held: Option<(u64, String)>,
    /// `directory_refused`: `None` for a document that lacks the member, and `Some(None)` where it reads `null`.
    pub refused: Option<Option<KeptRefusal>>,
    pub(crate) counts: Counts,
}

#[derive(Debug)]
pub enum Unbased {
    Absent(PathBuf),
    Unread(PathBuf, FileError),
    Shape(PathBuf, String),
    Format(PathBuf, u32),
    Zone {
        document: PathBuf,
        read: u16,
        config: u16,
    },
    Directory {
        document: PathBuf,
        configured: PathBuf,
    },
    Late {
        document: PathBuf,
        observed_at_us: u64,
        now_us: u64,
        bound_us: u64,
    },
    Unheld {
        document: PathBuf,
        outcome: Outcome,
        held: Option<(u64, String)>,
        prior: PathBuf,
        sha256: String,
    },
    Standing {
        document: PathBuf,
        read: Option<String>,
        configured: PathBuf,
        stands: Option<String>,
    },
}

const RULE: &str = "refused: `--prior` takes the copy of the directory that the running loop holds while it \
                    refuses its directory file, and";

fn bytes(sha256: Option<&str>) -> String {
    sha256.map_or_else(
        || "no bytes".to_owned(),
        |sha256| format!("bytes of SHA-256 {sha256}"),
    )
}

impl Unbased {
    fn cause(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Absent(document) => {
                write!(f, "the status document {} is absent", document.display())
            }
            Self::Unread(document, error) => write!(
                f,
                "the status document {} could not be read: {error}",
                document.display()
            ),
            Self::Shape(document, shape) => write!(
                f,
                "{} does not read as a status document: {shape}",
                document.display()
            ),
            Self::Format(document, format) => write!(
                f,
                "the status document {} is of format {format}, and this build reads format {HELD} to {}: a \
                 document states what its loop holds from format {HELD} on",
                document.display(),
                status::FORMAT
            ),
            Self::Zone {
                document,
                read,
                config,
            } => write!(
                f,
                "the status document {} is of zone {read}, the configuration's zone is {config}",
                document.display()
            ),
            Self::Directory {
                document,
                configured,
            } => write!(
                f,
                "the run of the status document {} rereads another directory file than {}",
                document.display(),
                configured.display()
            ),
            Self::Late {
                document,
                observed_at_us,
                now_us,
                bound_us,
            } => write!(
                f,
                "the status document {} is late: its tick started at {observed_at_us} us on the wall clock, \
                 this reading is at {now_us} us, and a document counts for {PERIODS} tick periods ({bound_us} us) \
                 behind its tick's start",
                document.display()
            ),
            Self::Unheld {
                document,
                outcome,
                held,
                prior,
                sha256,
            } => {
                let held = match held {
                    Some((version, held)) => format!("version {version}, SHA-256 {held}"),
                    None => "no directory".to_owned(),
                };
                write!(
                    f,
                    "the status document {} reads {} and its loop holds {held}; the bytes of {} have SHA-256 \
                     {sha256}",
                    document.display(),
                    outcome.word(),
                    prior.display()
                )
            }
            Self::Standing {
                document,
                read,
                configured,
                stands,
            } => write!(
                f,
                "the tick of the status document {} refused {}, and {} holds {}; a document of a later tick \
                 reads the file as it stands",
                document.display(),
                bytes(read.as_deref()),
                configured.display(),
                bytes(stands.as_deref())
            ),
        }
    }
}

impl fmt::Display for Unbased {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{RULE} ")?;
        self.cause(f)
    }
}

/// `Unkept` holds the cause for which [`read`] refused a `status.json` that stands in the state directory.
#[derive(Debug)]
pub(crate) struct Unkept(Unbased);

impl fmt::Display for Unkept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.cause(f)?;
        f.write_str("; this run keeps no refusal of the directory file from the run before it")
    }
}

fn digest(member: &str, text: String) -> Result<String, String> {
    match file::key(&text) {
        Some(_) => Ok(text),
        None => Err(format!("`{member}` is no 64 lowercase hexadecimal digits")),
    }
}

/// Reads `status.json` in the state directory of `target` as a private file of this process's user.
pub(crate) fn read(target: &Target) -> Result<Document, Unbased> {
    let path = target.state.join(status::JSON);
    let bytes = match file::read(&path, LIMIT, Access::Private) {
        Ok(bytes) => bytes,
        Err(FileError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Unbased::Absent(path));
        }
        Err(error) => return Err(Unbased::Unread(path, error)),
    };
    let read = |format| (HELD..=status::FORMAT).contains(&format);
    let parsed = file::format(&bytes).and_then(|format| match read(format) {
        false => Ok(Err(format)),
        true => serde_json::from_slice::<File>(&bytes).map(Ok),
    });
    let file = match parsed {
        Ok(Ok(file)) => file,
        Ok(Err(format)) => return Err(Unbased::Format(path, format)),
        Err(error) => return Err(Unbased::Shape(path, file::shape(&error, false))),
    };
    if file.zone != target.zone.0 {
        return Err(Unbased::Zone {
            document: path,
            read: file.zone,
            config: target.zone.0,
        });
    }
    if file.run.directory.as_ref() != Some(&target.directory) {
        return Err(Unbased::Directory {
            document: path,
            configured: target.directory.clone(),
        });
    }
    let (outcome, read, succession) = match file.directory_read {
        None => (Ok(Outcome::Unstated), Ok(None), None),
        Some(Read {
            outcome,
            sha256,
            succession,
        }) => {
            let outcome = match outcome.as_str() {
                "admitted" => Ok(Outcome::Admitted),
                "refused" => Ok(Outcome::Refused),
                "unread" => Ok(Outcome::Unread),
                _ => Err(
                    "`directory_read.outcome` is none of `admitted`, `refused` and `unread`"
                        .to_owned(),
                ),
            };
            let read = sha256.map(|text| digest("directory_read.sha256", text));
            (outcome, read.transpose(), succession)
        }
    };
    let held = file.directory_held.map(|Held { version, sha256 }| {
        digest("directory_held.sha256", sha256).map(|sha256| (version, sha256))
    });
    let refused = file.directory_refused.map(|stated| {
        let checked = stated.map(|refused| {
            digest("directory_refused.sha256", refused.sha256).map(|sha256| KeptRefusal {
                sha256,
                succession: refused.succession,
            })
        });
        checked.transpose()
    });
    match (outcome, read, held.transpose(), refused.transpose()) {
        (Ok(outcome), Ok(read), Ok(held), Ok(refused)) => Ok(Document {
            path,
            observed_at_us: file.observed_at_us,
            outcome,
            read,
            succession,
            held,
            refused,
            counts: file.part,
        }),
        (Err(shape), ..) | (_, Err(shape), ..) | (_, _, Err(shape), _) | (.., Err(shape)) => {
            Err(Unbased::Shape(path, shape))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Left {
    pub refused: KeptRefusal,
    pub held: status::Held,
    pub counts: Counts,
}

impl Left {
    pub(crate) fn count(&self, part: &mut ZonePart) {
        part.volumes[health_at(Some(Health::Lost))] = self.counts.volumes.lost;
        if let (1.., Some(oldest_us)) = (self.counts.stale_serving, self.counts.stale_oldest_us) {
            part.stale_serving = self.counts.stale_serving;
            part.stale_oldest_us = Some(oldest_us);
        }
    }
}

/// The refusal by succession that the last document keeps, with what its loop held. A document that lacks
/// `directory_refused` keeps the one its `directory_read` states.
pub(crate) fn left(target: &Target) -> Result<Option<Left>, Unkept> {
    let document = match read(target) {
        Ok(document) => document,
        Err(Unbased::Absent(_)) => return Ok(None),
        Err(unread) => return Err(Unkept(unread)),
    };
    let word = |text: &String| {
        let rule = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'(' | b')');
        (1..=64).contains(&text.len()) && text.bytes().all(rule)
    };
    let read = || {
        (document.outcome == Outcome::Refused).then_some(())?;
        Some(KeptRefusal {
            succession: document.succession?,
            sha256: document.read?,
        })
    };
    let refused = document.refused.unwrap_or_else(read);
    let refused = refused.filter(|refused| word(&refused.succession));
    Ok(refused
        .zip(document.held)
        .map(|(refused, (version, sha256))| Left {
            refused,
            held: status::Held { version, sha256 },
            counts: document.counts,
        }))
}

pub(crate) struct Named<'a> {
    pub prior: &'a Path,
    pub sha256: &'a str,
    /// `stands` contains the directory file's SHA-256 digest, or `None` if the file is missing or unreadable.
    pub stands: Option<&'a str>,
}

impl Document {
    /// `takes` checks HELD-BASE for `named` at wall-clock time `now_us`.
    pub(crate) fn takes(
        self,
        named: &Named<'_>,
        target: &Target,
        now_us: u64,
    ) -> Result<(), Unbased> {
        let Self {
            path: document,
            observed_at_us,
            outcome,
            read,
            held,
            succession: _,
            refused: _,
            counts: _,
        } = self;
        let bound_us = PERIODS.saturating_mul(target.tick_us);
        let age_us = now_us.checked_sub(observed_at_us);
        if !age_us.is_some_and(|age_us| age_us <= bound_us) {
            return Err(Unbased::Late {
                document,
                observed_at_us,
                now_us,
                bound_us,
            });
        }
        let holds = (held.as_ref()).is_some_and(|(_, held)| held == named.sha256);
        if outcome != Outcome::Refused || !holds {
            return Err(Unbased::Unheld {
                document,
                outcome,
                held,
                prior: named.prior.to_owned(),
                sha256: named.sha256.to_owned(),
            });
        }
        if read.as_deref() != named.stands {
            return Err(Unbased::Standing {
                document,
                read,
                configured: target.directory.clone(),
                stands: named.stands.map(str::to_owned),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "base_tests.rs"]
pub(crate) mod tests;
