//! Only flushed console text reaches the consumer. Truncation remains observable even when a later
//! operation fails.

use std::io::{self, Read, Write};

use super::decoding::decode_console;

/// Writes up to `limit` characters to the open log and delivers each nonempty kept part, including
/// any line feed, after its flush. Reads continue at the limit. Returns whether any piece was cut
/// and the result of draining the stream. A write extending a file past its soft file-size limit
/// can raise SIGXFSZ. Its unblocked default action terminates the process; a caller that needs
/// the EFBIG result can ignore SIGXFSZ or install [`crate::stream::catch_file_size_signal`].
///
/// # Errors
///
/// The first terminal read, write or flush error ends the drain. A failed part can leave bytes
/// in the log. Only successfully flushed parts reach `kept`; the first return value includes
/// any cut made before the error.
pub fn log_console(
    input: impl Read,
    mut log: impl Write,
    mut limit: usize,
    mut kept: impl FnMut(&str),
) -> (bool, io::Result<()>) {
    let mut truncated = false;
    let result = decode_console(input, |piece| {
        if limit == 0 {
            truncated = true;
            return Ok(());
        }
        let chars = piece.chars().count();
        let end = if chars > limit {
            truncated = true;
            piece.char_indices().nth(limit).expect("cut within piece").0
        } else {
            piece.len()
        };
        let part = &piece[..end];
        log.write_all(part.as_bytes())?;
        loop {
            match log.flush() {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                result => break result?,
            }
        }
        limit = limit.saturating_sub(chars);
        kept(part);
        Ok(())
    });
    (truncated, result)
}
