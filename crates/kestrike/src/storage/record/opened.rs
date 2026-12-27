//! A path can name a different file on a later lookup, so `Opened` uses the scan's descriptor for both file
//! identification and reads. Each pass over the image, the digest and the scan, reads it front to back, so the
//! descriptor carries the kernel's sequential advice.

use std::fmt;
use std::fs::{File, Metadata};
use std::io::{self, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt};

use sha2::{Digest, Sha256};

use crate::bind::{Host, Part, is_serial};

const DIGEST_READ: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sha256Value(pub [u8; 32]);

impl Sha256Value {
    pub fn stated(text: &str) -> Option<Self> {
        let nibble = |digit: u8| match digit {
            b'0'..=b'9' => Some(digit - b'0'),
            b'a'..=b'f' => Some(digit - b'a' + 10),
            _ => None,
        };
        let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
            return None;
        };
        let mut value = [0; 32];
        if pairs.len() != value.len() {
            return None;
        }
        for (byte, [high, low]) in value.iter_mut().zip(pairs) {
            *byte = nibble(*high)? << 4 | nibble(*low)?;
        }
        Some(Self(value))
    }
}

impl fmt::Display for Sha256Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    File {
        device: u64,
        inode: u64,
        len: u64,
    },
    Device {
        number: u64,
        part: Result<Part, &'static str>,
        serial: Result<String, &'static str>,
        len: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    pub(super) modified: (i64, i64),
    pub(super) changed: (i64, i64),
}

impl Stamp {
    fn of(meta: &Metadata) -> Self {
        Self {
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

#[derive(Debug)]
pub struct Opened {
    pub(super) file: File,
    pub(super) identity: Identity,
    pub(super) stamp: Stamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stated(Value);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Serial(String),
    Sha256(Sha256Value),
}

impl Stated {
    pub fn serial(text: &str) -> Option<Self> {
        is_serial(text).then(|| Self(Value::Serial(text.to_owned())))
    }

    pub fn sha256(text: &str) -> Option<Self> {
        Sha256Value::stated(text).map(|digest| Self(Value::Sha256(digest)))
    }

    pub fn is_digest(&self) -> bool {
        matches!(self.0, Value::Sha256(_))
    }
}

impl fmt::Display for Stated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Value::Serial(serial) => write!(f, "serial {serial}"),
            Value::Sha256(digest) => write!(f, "sha256 {digest}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Differs {
    SerialOfFile,
    SerialOfPartition,
    SerialUnread(&'static str),
    Serial {
        read: String,
        stated: String,
    },
    DigestOfDevice,
    Digest {
        read: Sha256Value,
        stated: Sha256Value,
    },
    Length {
        at_open: u64,
        now: u64,
    },
    Changed,
}

impl fmt::Display for Differs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SerialOfFile => {
                f.write_str("--serial states a device's serial and the image is a regular file")
            }
            Self::SerialOfPartition => f.write_str(
                "--serial states a whole namespace's serial and the image is a partition",
            ),
            Self::SerialUnread(cause) => {
                write!(f, "the serial of the image's controller is unread: {cause}")
            }
            Self::Serial { read, stated } => write!(
                f,
                "the image's controller reads serial {read} and --serial states {stated}"
            ),
            Self::DigestOfDevice => {
                f.write_str("--sha256 states a file's digest and the image is a block device")
            }
            Self::Digest { read, stated } => {
                write!(
                    f,
                    "the image reads sha256 {read} and --sha256 states {stated}"
                )
            }
            Self::Length { at_open, now } => write!(
                f,
                "the image's length moved from {at_open} to {now} bytes behind its digest"
            ),
            Self::Changed => {
                f.write_str("the image's modification or change time moved behind its digest")
            }
        }
    }
}

impl Identity {
    pub fn bytes(&self) -> u64 {
        match *self {
            Self::File { len, .. } | Self::Device { len, .. } => len,
        }
    }

    pub(super) fn differs(
        &self,
        stated: &Stated,
        digest: impl FnOnce(u64) -> io::Result<Sha256Value>,
    ) -> io::Result<Option<Differs>> {
        Ok(match (self, &stated.0) {
            (Self::File { .. }, Value::Serial(_)) => Some(Differs::SerialOfFile),
            (Self::Device { .. }, Value::Sha256(_)) => Some(Differs::DigestOfDevice),
            (Self::Device { part, serial, .. }, Value::Serial(stated)) => match (part, serial) {
                (Err(cause), _) | (Ok(Part::Whole), Err(cause)) => {
                    Some(Differs::SerialUnread(cause))
                }
                (Ok(Part::Partition), _) => Some(Differs::SerialOfPartition),
                (Ok(Part::Whole), Ok(read)) => (read != stated).then(|| Differs::Serial {
                    read: read.clone(),
                    stated: stated.clone(),
                }),
            },
            (Self::File { len, .. }, Value::Sha256(stated)) => {
                let read = digest(*len)?;
                (read != *stated).then_some(Differs::Digest {
                    read,
                    stated: *stated,
                })
            }
        })
    }
}

impl Opened {
    pub fn of(file: File, host: &Host) -> io::Result<Self> {
        let meta = file.metadata()?;
        let kind = meta.file_type();
        if !kind.is_file() && !kind.is_block_device() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file or block device",
            ));
        }
        // The advice doubles the window the kernel reads ahead of this descriptor's reads. Where the kernel
        // refuses it, the reads go on under the window they had.
        // SAFETY: `file` is open for the call's duration, and the advice takes no pointer.
        let _ = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_SEQUENTIAL) };
        let mut cursor = &file;
        let at = cursor.stream_position()?;
        let len = cursor.seek(SeekFrom::End(0))?;
        cursor.seek(SeekFrom::Start(at))?;
        let identity = if kind.is_file() {
            Identity::File {
                device: meta.dev(),
                inode: meta.ino(),
                len,
            }
        } else {
            let number = meta.rdev();
            let numbers = (libc::major(number), libc::minor(number));
            let (part, serial) = host.block_device(numbers);
            Identity::Device {
                number,
                part,
                serial,
                len,
            }
        };
        Ok(Self {
            file,
            identity,
            stamp: Stamp::of(&meta),
        })
    }

    pub fn file(&self) -> &File {
        &self.file
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Whether the opened image differs from `stated`. A stated digest reads the whole file, and `read` is
    /// called with the offset of each of those reads ahead of it; a stated serial makes no such read.
    pub fn differs(&self, stated: &Stated, read: impl FnMut(u64)) -> io::Result<Option<Differs>> {
        self.identity
            .differs(stated, |len| digest(&self.file, len, read))
    }

    pub fn moved(&self) -> io::Result<Option<Differs>> {
        let at_open = match self.identity {
            Identity::Device { .. } => return Ok(None),
            Identity::File { len, .. } => len,
        };
        let meta = self.file.metadata()?;
        let now = meta.len();
        Ok(if now != at_open {
            Some(Differs::Length { at_open, now })
        } else if Stamp::of(&meta) != self.stamp {
            Some(Differs::Changed)
        } else {
            None
        })
    }
}

impl fmt::Display for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let number = |number: u64| format!("{}:{}", libc::major(number), libc::minor(number));
        match self {
            Self::File { device, inode, len } => write!(
                f,
                "regular file, device {} inode {inode}, {len} bytes",
                number(*device)
            ),
            Self::Device {
                number: device,
                part,
                serial,
                len,
            } => {
                write!(f, "block device {}, ", number(*device))?;
                match (part, serial) {
                    (Ok(Part::Whole), Ok(_)) => f.write_str("whole namespace")?,
                    (Ok(Part::Whole), Err(_)) => f.write_str("whole device")?,
                    (Ok(Part::Partition), _) => f.write_str("partition")?,
                    (Err(cause), _) => write!(f, "part unread ({cause})")?,
                }
                match serial {
                    Ok(serial) => write!(f, ", controller serial {serial}")?,
                    Err(cause) => write!(f, ", controller serial unread ({cause})")?,
                }
                write!(f, ", {len} bytes")
            }
        }
    }
}

fn digest(file: &File, len: u64, mut read: impl FnMut(u64)) -> io::Result<Sha256Value> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; DIGEST_READ];
    let mut offset = 0;
    while offset < len {
        let room = usize::try_from(len - offset).map_or(DIGEST_READ, |left| left.min(DIGEST_READ));
        read(offset);
        file.read_exact_at(&mut buffer[..room], offset)?;
        hash.update(&buffer[..room]);
        offset += room as u64;
    }
    Ok(Sha256Value(hash.finalize().into()))
}
