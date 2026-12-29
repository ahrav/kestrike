//! The comparison of one run's `MEASURE` lines with the record, row by row, and its report.

/// The two marks of a line that the comparison refuses.
pub(super) const REFUSED_MARKS: [&str; 2] = ["", ""];

/// What a comparison prints, and whether a row of the record failed or was not judged.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Compared {
    /// The `COMPARE` lines in the record's order, and the closing line.
    pub(super) out: String,
    /// One note for each line whose target the record lacks.
    pub(super) notes: Vec<String>,
    pub(super) failed: bool,
}

/// Refuses every comparison.
pub(super) fn compared(
    _lines: &[u8],
    _record: &[u8],
    _targets: &[u8],
) -> Result<Compared, (usize, String)> {
    Err((0, "the comparison is not written".to_owned()))
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
