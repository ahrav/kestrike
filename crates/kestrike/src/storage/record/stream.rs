//! Writing a line to a standard stream can overwrite image data if the stream refers to the image's inode or
//! to a block device that overlaps the image.

use std::fmt;
use std::fs::Metadata;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Node {
    Regular { device: u64, inode: u64 },
    Block,
    Other,
}

impl Node {
    pub fn of(meta: &Metadata) -> Self {
        let kind = meta.file_type();
        if kind.is_block_device() {
            Self::Block
        } else if kind.is_file() {
            Self::Regular {
                device: meta.dev(),
                inode: meta.ino(),
            }
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Node(Node),
    Absent,
    Unread,
}

impl Target {
    pub fn of(read: io::Result<Metadata>) -> Self {
        match read {
            Ok(meta) => Self::Node(Node::of(&meta)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::Absent,
            Err(_) => Self::Unread,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withheld {
    Image,
    Block,
    Uncompared,
}

impl fmt::Display for Withheld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Image => "is the image",
            Self::Block => "is a block device, which can share bytes with the image",
            Self::Uncompared => "is a file that could not be compared with the image",
        })
    }
}

pub fn withheld(named: Target, stream: Node) -> Option<Withheld> {
    match (stream, named) {
        (Node::Block, _) => Some(Withheld::Block),
        (Node::Other, _) | (Node::Regular { .. }, Target::Absent) => None,
        (Node::Regular { .. }, Target::Unread) => Some(Withheld::Uncompared),
        (Node::Regular { .. }, Target::Node(image)) => (stream == image).then_some(Withheld::Image),
    }
}
