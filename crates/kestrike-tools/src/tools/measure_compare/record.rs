//! The reader of the benchmark's recorded baseline.

/// What the comparison reads of a whole record.
#[derive(Debug)]
pub(super) struct Record;

impl Record {
    /// Refuses every record.
    pub(super) fn read(_bytes: &[u8]) -> Result<Record, String> {
        Err("the reader is not written".to_owned())
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
