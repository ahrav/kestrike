use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::{self, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::bind::{Host, device_number};

const DIGEST_READ: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sha256Value(pub [u8; 32]);

impl Sha256Value {
    pub fn stated(text: &str) -> Option<Self> {
        let digits = text.as_bytes();
        if digits.len() != 64
            || !digits
                .iter()
                .all(|digit| b"0123456789abcdef".contains(digit))
        {
            return None;
        }
        let mut value = [0; 32];
        for (byte, pair) in value.iter_mut().zip(digits.as_chunks::<2>().0) {
            let pair = std::str::from_utf8(pair).ok()?;
            *byte = u8::from_str_radix(pair, 16).ok()?;
        }
        Some(Self(value))
    }
}

impl fmt::Display for Sha256Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Whole,
    Partition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opened {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stated {
    Serial(String),
    Sha256(Sha256Value),
}

impl fmt::Display for Stated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Serial(serial) => write!(f, "serial {serial}"),
            Self::Sha256(digest) => write!(f, "sha256 {digest}"),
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
        }
    }
}

impl Opened {
    pub fn of(file: &File, host: &Host) -> io::Result<Self> {
        let meta = file.metadata()?;
        let kind = meta.file_type();
        if !kind.is_file() && !kind.is_block_device() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a regular file or block device",
            ));
        }
        let len = (&*file).seek(SeekFrom::End(0))?;
        if kind.is_file() {
            return Ok(Self::File {
                device: meta.dev(),
                inode: meta.ino(),
                len,
            });
        }
        let number = meta.rdev();
        let (part, serial) = shown(&host.sys, (libc::major(number), libc::minor(number)));
        Ok(Self::Device {
            number,
            part,
            serial,
            len,
        })
    }

    pub fn bytes(&self) -> u64 {
        match *self {
            Self::File { len, .. } | Self::Device { len, .. } => len,
        }
    }

    pub fn is(&self, stream: &Metadata) -> bool {
        match *self {
            Self::File { device, inode, .. } => (stream.dev(), stream.ino()) == (device, inode),
            Self::Device { number, .. } => {
                stream.file_type().is_block_device() && stream.rdev() == number
            }
        }
    }

    pub fn unmoved(&self, file: &File) -> io::Result<()> {
        let (at_open, now) = (self.bytes(), file.metadata()?.len());
        if matches!(self, Self::File { .. }) && now != at_open {
            return Err(io::Error::other(format!(
                "the image's length moved from {at_open} to {now} bytes behind its digest"
            )));
        }
        Ok(())
    }

    pub fn differs(&self, file: &File, stated: &Stated) -> io::Result<Option<Differs>> {
        Ok(match (self, stated) {
            (Self::File { .. }, Stated::Serial(_)) => Some(Differs::SerialOfFile),
            (Self::Device { .. }, Stated::Sha256(_)) => Some(Differs::DigestOfDevice),
            (Self::Device { part, serial, .. }, Stated::Serial(stated)) => match (part, serial) {
                (Err(cause), _) | (Ok(Part::Whole), Err(cause)) => {
                    Some(Differs::SerialUnread(cause))
                }
                (Ok(Part::Partition), _) => Some(Differs::SerialOfPartition),
                (Ok(Part::Whole), Ok(read)) => (read != stated).then(|| Differs::Serial {
                    read: read.clone(),
                    stated: stated.clone(),
                }),
            },
            (Self::File { len, .. }, Stated::Sha256(stated)) => {
                let read = digest(file, *len)?;
                (read != *stated).then_some(Differs::Digest {
                    read,
                    stated: *stated,
                })
            }
        })
    }
}

impl fmt::Display for Opened {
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
                match part {
                    Ok(Part::Whole) => f.write_str("whole namespace")?,
                    Ok(Part::Partition) => f.write_str("partition")?,
                    Err(cause) => write!(f, "part unread ({cause})")?,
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

fn digest(file: &File, len: u64) -> io::Result<Sha256Value> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; DIGEST_READ];
    let mut offset = 0;
    while offset < len {
        let room = usize::try_from(len - offset).map_or(DIGEST_READ, |left| left.min(DIGEST_READ));
        file.read_exact_at(&mut buffer[..room], offset)?;
        hash.update(&buffer[..room]);
        offset += room as u64;
    }
    Ok(Sha256Value(hash.finalize().into()))
}

pub(super) fn shown(
    sys: &Path,
    number: (u32, u32),
) -> (Result<Part, &'static str>, Result<String, &'static str>) {
    let entry = sys
        .join("dev/block")
        .join(format!("{}:{}", number.0, number.1));
    let stated = Host::read(&entry.join("dev")).and_then(|text| device_number(&text));
    if stated != Some(number) {
        let cause = "no sysfs entry states the device number";
        return (Err(cause), Err(cause));
    }
    let part = match fs::read(entry.join("partition")) {
        Ok(_) => Part::Partition,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Part::Whole,
        Err(_) => {
            let cause = "the partition attribute of the sysfs entry is unreadable";
            return (Err(cause), Err(cause));
        }
    };
    let whole = match part {
        Part::Whole => entry,
        Part::Partition => entry.join(".."),
    };
    (Ok(part), serial(sys, &whole))
}

fn serial(sys: &Path, whole: &Path) -> Result<String, &'static str> {
    let unlisted = "the device hangs under no controller that class/nvme lists";
    let controller = fs::canonicalize(whole.join("device")).map_err(|_| unlisted)?;
    let name = controller.file_name().ok_or(unlisted)?;
    let listed = fs::canonicalize(sys.join("class/nvme").join(name)).map_err(|_| unlisted)?;
    if listed != controller {
        return Err(unlisted);
    }
    Host::identity_field(&controller.join("serial"))
        .filter(|serial| !serial.is_empty())
        .ok_or("the controller's serial attribute is unreadable")
}
