//! Every Python file Git tracks in the checkout has a row file under `rows/` of this directory and
//! holds at most the row file's count of lines.
//!
//! The row file of a tracked file whose name ends in `.py` stands at `rows/<path>.lines`, where
//! `path` is the Python file's path relative to the checkout root. It holds a decimal count and
//! one line feed, and the count caps the Python file's `wc -l` count (line feed bytes). Each
//! tracked file under `rows/` is the row file of one tracked Python file. [`rule`] compares a
//! listing of Python files with a listing of row files and tests the comparison with fixture
//! listings. [`checkout`] lists, counts and reads the checkout's files and applies the comparison
//! to them.

#[cfg(target_os = "linux")]
mod checkout;
mod rule;
