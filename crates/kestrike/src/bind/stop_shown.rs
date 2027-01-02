//! The cause of a bind or a release that could not show the stop of a function it was to take from a driver or to give on to one.
//!
//! A function that did not stop can write into memory that its earlier driver freed and that another user has by then. So where the stop of a function is not shown, the binder gives the function to nobody.
//!
//! Invariants:
//!
//! - STOP-UNSHOWN: behind [`StopUnshown`] nothing is restored. The function stays where the refusal found it, on `vfio-pci`, on its kernel driver with the binder's override, or on no driver; the record stays; and the mark of the boot is laid in the state directory (`Binder::marked`), so that each later bind, release and start of the boot in that directory refuses. The act is the platform's stop of the host.
//! - BY-THE-WORD: a record that says no stop was shown for its function (`STOP-UNSHOWN` in `mappings.rs`) refuses its release where the function stands off its kernel driver ([`by_word`]): the bind ended behind its unbind, and no later reading shows what that bind would have read.

use std::fmt;

use super::BootMarkRefusal;

/// STOP-UNSHOWN: the cause of a bind or a release that could not show the stop of a function it was to take or to give on.
#[derive(Debug)]
pub struct StopUnshown {
    pub bdf: String,
    /// What refused and what it read, in words.
    pub refusal: String,
    /// `None` where the mark of the boot stands in the state directory behind the refusal, so that each later bind, release and start of the boot refuses by it; else why it was not laid.
    pub unmarked: Option<BootMarkRefusal>,
}

impl StopUnshown {
    /// The cause at `bdf` with the refusal `refusal`, with the mark's lay still to make.
    pub(super) fn at(bdf: &str, refusal: String) -> Box<Self> {
        Box::new(Self {
            bdf: bdf.to_owned(),
            refusal,
            unmarked: None,
        })
    }
}

impl fmt::Display for StopUnshown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            bdf,
            refusal,
            unmarked,
        } = self;
        write!(
            f,
            "the stop of the function at {bdf} is not shown: {refusal}; "
        )?;
        match unmarked {
            None => f.write_str("the mark of the boot stands"),
            Some(lay) => write!(f, "the mark of the boot was not laid: {lay}"),
        }
    }
}

/// BY-THE-WORD: the cause of a release whose record says that its bind showed no stop of the function at `bdf`, where the function stands off its kernel driver.
pub(super) fn by_word(bdf: &str) -> Box<StopUnshown> {
    StopUnshown::at(bdf, WORD.to_owned())
}

/// What a cause says of such a record.
const WORD: &str = "the record says that its bind showed no stop of this function, and the function stands off its kernel driver: the bind ended behind its unbind, and no later reading shows what that bind would have read";
