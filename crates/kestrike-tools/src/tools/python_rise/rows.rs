//! The row file sets the ceiling for a Python file's count of line feed bytes.
//!
//! For Python file `<path>`, the row-file path is [`ROWS`] followed by `<path>.lines`.
//! [`ceiling`] parses the row's decimal limit followed by one line feed.
//! [`feeds`] counts one line per line feed byte in the Python file.

/// The directory of the row files, from the checkout's top level, with its closing slash.
pub const ROWS: &str = "crates/kestrike-tools/tests/python_lines/rows/";

/// The most bytes a row file holds. A ceiling of 64 bits takes 20 digits and one line feed.
pub const ROW_BYTES: u64 = 64;

/// `row_path` returns the checkout-relative row-file path for `python`.
pub fn row_path(python: &[u8]) -> Vec<u8> {
    [ROWS.as_bytes(), python, b".lines"].concat()
}

/// `rowed` returns the path of the Python file whose row file stands at `row`, or `None` for a
/// path that is no row file's.
pub fn rowed(row: &[u8]) -> Option<&[u8]> {
    row.strip_prefix(ROWS.as_bytes())?.strip_suffix(b".lines")
}

/// `ceiling` returns the row's `u64` value when `held` contains its ASCII decimal representation
/// with no leading zeros except for `0`, followed by exactly one line feed. Otherwise it returns
/// `None`.
pub fn ceiling(held: &[u8]) -> Option<u64> {
    let digits = held.strip_suffix(b"\n")?;
    let plain = digits == b"0"
        || (!digits.starts_with(b"0")
            && !digits.is_empty()
            && digits.iter().all(u8::is_ascii_digit));
    if !plain {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

pub fn feeds(bytes: &[u8]) -> u64 {
    let count = bytes.iter().filter(|&&byte| byte == b'\n').count();
    u64::try_from(count).unwrap_or(u64::MAX)
}
