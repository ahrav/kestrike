//! Every Python file Git tracks in the checkout has a row in `counts.txt` of this directory and
//! holds at most the row's count of lines.
//!
//! A row is `<lines> <path>` for a tracked file whose name ends in `.py`. Rows sort by path bytes.
//! `lines` caps the file's `wc -l` count (line feed bytes), and `path` is relative to the checkout
//! root. [`rule`] compares a listing with the table text and tests the comparison with fixture
//! listings and tables. [`checkout`] lists and counts the checkout's files and applies the
//! comparison to them.

#[cfg(target_os = "linux")]
mod checkout;
mod rule;
