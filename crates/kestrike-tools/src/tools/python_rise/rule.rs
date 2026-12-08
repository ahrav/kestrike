//! [`frozen`] and [`fault`] judge one Python file's change in one commit against the commit's
//! first parent.
//!
//! [`frozen`] rejects every change to a path outside the base's exceptions, so a commit passes
//! for such a path only where it deletes it. [`fault`] checks a path that the base's exceptions
//! name. It reports a fault when the commit adds the file, when Git counts more lines added than
//! removed, or when Git omits the line counts. The commit's row file lifts that fault
//! only where its count equals the file's count of line feed bytes at the commit and the commit
//! adds the row file or raises the count its first parent holds.

use super::rows::{ROW_BYTES, ceiling};

/// `Some((added, removed))` holds Git's line counts; `None` means Git omitted the counts, as it
/// does for binary files.
pub type Counts = Option<(u64, u64)>;

/// The row file of a changed Python file at the commit's first parent, for a row file the commit
/// sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Before {
    /// The first parent holds no entry at the row file's path: the commit adds the row file.
    Absent,
    /// The first parent's entry at the row file's path is a link or a gitlink.
    Irregular,
    /// The row file's bytes at the first parent.
    Held(Vec<u8>),
}

/// The row file of a changed Python file, as the commit leaves it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// The commit holds the row file's bytes as its first parent does, holds none, or deletes it.
    Kept,
    /// The commit sets the row file, and either path refers to a nonregular file at the commit.
    Irregular,
    /// The commit adds the row file or changes its bytes: `held` is the row file's bytes at the
    /// commit, `lines` the Python file's count of line feed bytes there, and `before` the row
    /// file at the first parent.
    Set {
        held: Vec<u8>,
        lines: u64,
        before: Before,
    },
}

/// One path whose name ends in `.py` that a commit adds or changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The path's bytes, from the top of the tree.
    pub path: Vec<u8>,
    /// Whether the caller judges the path as a file the commit adds.
    pub added: bool,
    pub counts: Counts,
    pub row: Row,
}

/// `shown` writes `bytes` as one line: UTF-8 as it stands, each other byte as `\udcXX`, and each
/// nonprintable character as its escape.
pub fn shown(bytes: &[u8]) -> String {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    crate::text::escaped(&crate::text::Text::from_os(OsStr::from_bytes(bytes)).to_string())
}

/// `raised` returns the fault of a row file whose bytes a commit sets and whose Python file the
/// base's exceptions name no path for: the commit adds it, raises its count, or leaves no count
/// to compare, where `held` or `before`, its bytes as a regular file at the commit and at the
/// first parent, is absent or holds no count. A commit that lowers the count passes.
pub fn raised(added: bool, held: Option<&[u8]>, before: Option<&[u8]>) -> Option<String> {
    if added {
        return Some("the commit adds the row file".to_owned());
    }
    match (held.and_then(ceiling), before.and_then(ceiling)) {
        (Some(count), Some(earlier)) if count <= earlier => None,
        (Some(count), Some(earlier)) => Some(format!(
            "the commit raises the row file's count from {earlier} to {count}"
        )),
        _ => Some("no count shows that the commit leaves the row file's count unraised".to_owned()),
    }
}

/// `rise` reports why a change fails when the commit keeps the row file: the commit adds the
/// file, Git counts more lines added than removed, or Git omits the line counts.
fn rise(change: &Change) -> Option<&'static str> {
    match (change.added, change.counts) {
        (true, _) => Some("the commit adds the file"),
        (false, None) => Some("no count shows that the commit adds no more lines than it removes"),
        (false, Some((added, removed))) if added > removed => {
            Some("the commit adds more lines than it removes")
        }
        (false, Some(_)) => None,
    }
}

fn named(change: &Change, reason: &str) -> String {
    let counted = match change.counts {
        Some((added, removed)) => format!("+{added} -{removed} lines"),
        None => "lines not counted, Git reads the file as binary".to_owned(),
    };
    format!("{}: {counted}: {reason}", shown(&change.path))
}

/// `frozen` uses `CHANGED` for an existing file outside the base's exceptions when Git counts
/// at least as many removals as additions: an edit in place, lines removed, or a new mode.
pub const CHANGED: &str = "the commit changes the file, and only its deletion passes";

/// `frozen` returns the diagnostic following the commit's id for a change of a Python path
/// outside the base's exceptions: the path, the counted lines and the fault. The fault is the
/// reason of [`rise`], and [`CHANGED`] for each change that [`rise`] passes. `frozen` applies
/// the same rule to every `change.row` value.
pub fn frozen(change: &Change) -> String {
    named(change, rise(change).unwrap_or(CHANGED))
}

/// `fault` checks a change of a Python path that the base's exceptions name. It returns `None`
/// if the change passes. Otherwise, it returns the diagnostic following the
/// commit's id: the path, the counted lines and the fault, then the row file's state where
/// `change.row` is `Row::Irregular` or a `Row::Set` that lifts no fault. A `Row::Set` lifts the
/// fault where its count equals the file's and its `before` is `Before::Absent` or holds a
/// lower count.
pub fn fault(change: &Change) -> Option<String> {
    let reason = rise(change)?;
    let row = shown(&super::rows::row_path(&change.path));
    let denied = match &change.row {
        Row::Kept => String::new(),
        Row::Irregular => {
            format!("; the row file {row} or the Python file is no regular file at the commit")
        }
        Row::Set { held, .. } if u64::try_from(held.len()).is_ok_and(|size| size > ROW_BYTES) => {
            format!(
                "; the row file {row} holds more than {ROW_BYTES} bytes at the commit, where a \
                 count of lines and one line feed take 21 at most"
            )
        }
        Row::Set {
            held,
            lines,
            before,
        } => match ceiling(held) {
            Some(count) if count == *lines => {
                let raised = match before {
                    Before::Absent => return None,
                    Before::Irregular => None,
                    Before::Held(bytes) => ceiling(bytes),
                };
                match raised {
                    Some(earlier) if earlier < count => return None,
                    Some(earlier) => format!(
                        "; the row file {row} holds {count} at the commit and {earlier} at its \
                         first parent, and only a row file the commit adds or raises lifts the \
                         fault"
                    ),
                    None => format!(
                        "; the row file {row} holds {count} at the commit and no count of lines \
                         at its first parent, and only a row file the commit adds or raises \
                         lifts the fault"
                    ),
                }
            }
            Some(count) => format!(
                "; the row file {row} holds {count} at the commit and the file {lines} lines"
            ),
            None => format!(
                "; the row file {row} holds {:?} at the commit, which is not a count of lines, \
                 decimal digits with no leading zero that fit 64 bits, and one line feed",
                String::from_utf8_lossy(held)
            ),
        },
    };
    Some(named(change, reason) + &denied)
}
