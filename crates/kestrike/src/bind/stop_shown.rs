//! The cause of a bind or a release that ends because the stop of a function is not shown.
//!
//! A function that did not stop can write into memory that its earlier driver freed and that another user has by then. So where a record says that the stop of its function is not shown, the binder gives the function to nobody.
//!
//! Nothing in this module, and no bind or release of the binder, stops a function or reads a stop of one back. A bind or a release that ends without this cause has shown no stop either: the cause is returned for a record that says so (BY-THE-WORD), and its absence says nothing of a function.
//!
//! Invariants:
//!
//! - STOP-UNSHOWN: behind [`StopUnshown`] nothing is restored. The function stays where the refusal found it, on `vfio-pci`, on its kernel driver with the binder's override, or on no driver; the record stays; and the mark of the boot is laid in the state directory (`Binder::marked`), so that each later bind, release and start of the boot in that directory refuses. The act is the platform's stop of the host.
//! - BY-THE-WORD: a record that says no stop is shown for its function (`STOP-UNSHOWN` in `mappings.rs`) refuses its release where the function stands off its kernel driver ([`by_word`]): the function was taken from that driver, and no later reading shows whether it was off when the driver freed its memory.

use std::fmt;

use super::BootMarkRefusal;

/// A PCI function as the binder reaches it with no driver of its own on the function: by the files of the function's sysfs directory, whoever holds the function. Its one implementer is the scripted controller of the cases.
#[cfg(test)]
pub(super) trait Function {
    /// The words at `offsets` of the function's first memory region, each read once, in the order asked. A 64-bit register is two words, the low one at its offset.
    ///
    /// # Errors
    ///
    /// Why no word was read, in words.
    fn words<const N: usize>(&self, offsets: [usize; N]) -> Result<[u32; N], String>;

    /// Writes each `(offset, word)` to the function's first memory region, once, in their order.
    ///
    /// # Errors
    ///
    /// Why nothing was written, in words.
    fn write_words(&self, words: &[(usize, u32)]) -> Result<(), String>;

    /// The `N` bytes at `offset` of the function's configuration space.
    ///
    /// # Errors
    ///
    /// Why the bytes were not read, in words.
    fn space<const N: usize>(&self, offset: usize) -> Result<[u8; N], String>;

    /// Has the kernel wake the function and keep it awake, by `on` written into its `power/control`.
    ///
    /// # Errors
    ///
    /// Why nothing was written, in words.
    fn keep_awake(&self) -> Result<(), String>;

    /// The requests that the function's block device counts in flight, reads and writes.
    ///
    /// # Errors
    ///
    /// Why the counts were not read, in words.
    fn in_flight(&self) -> Result<(u64, u64), String>;
}

/// STOP-UNSHOWN: the cause of a bind or a release that ends because the stop of a function is not shown. No bind and no release shows such a stop, so a result without this cause says nothing of one.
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

/// BY-THE-WORD: the cause of a release whose record says that no stop of the function at `bdf` is shown, where the function stands off its kernel driver.
pub(super) fn by_word(bdf: &str) -> Box<StopUnshown> {
    StopUnshown::at(bdf, WORD.to_owned())
}

/// What a cause says of such a record.
const WORD: &str = "the record says that no stop of this function is shown, and the function stands off its kernel driver: it was taken from that driver, and no later reading shows whether it was off when the driver freed its memory";
