//! A leaf names the physical place, check word and log version of each mapped block.

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Op(pub u64);

/// A place in bytes from the start of the member's place, a multiple of a block. Bits 62 and 63 are marks of the caller, outside the address.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Place(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stored {
    pub place: Place,
    pub word: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mapping {
    pub stored: Stored,
    pub birth: Op,
    /// The view in which the entry of `birth` was appended. Two entries of one op in two views are two versions.
    pub view: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refused {
    Limits,
    Memory,
    Order,
    Span,
    /// An entry outside what a leaf holds: a place off a block or at 256 TiB and above, a view at 2^36 and above, or a birth of 0 or at 2^54 and above.
    Entry,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<F> {
    Refused(Refused),
    Io(F),
    Corrupt,
}

impl<F> From<Refused> for Error<F> {
    fn from(refused: Refused) -> Self {
        Self::Refused(refused)
    }
}
