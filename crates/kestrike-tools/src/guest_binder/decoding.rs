//! Console pieces count Unicode scalar values after newline translation. A read boundary can split
//! a UTF-8 sequence, a CRLF pair, or a piece.

use std::io::{self, Read};

use super::LINE_CHARS;

/// Decodes UTF-8 with U+FFFD for malformed sequences. An incomplete suffix of up to three bytes
/// waits for the next read and becomes one U+FFFD at EOF. CR and CRLF each become LF. A piece ends
/// at LF or the [`LINE_CHARS`]th scalar, including any LF, whichever comes first. Each complete
/// piece reaches `emit` before the next read. A trailing CR waits for another scalar or EOF;
/// EOF delivers any remaining text with its existing ending.
///
/// # Errors
///
/// Interrupted reads retry with the same decoder state. A terminal read error drops the unfinished
/// piece. A consumer error stops delivery immediately, including when EOF completes the last piece.
pub fn decode_console(
    input: impl Read,
    mut emit: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<()> {
    decode_counted(input, |piece, _| emit(piece))
}

pub(super) fn decode_counted(
    mut input: impl Read,
    mut emit: impl FnMut(&str, usize) -> io::Result<()>,
) -> io::Result<()> {
    let mut piece = String::new();
    let mut count = 0;
    let mut cr = false;
    let mut push = |c| {
        piece.push(c);
        count += 1;
        if c == '\n' || count == LINE_CHARS {
            emit(&piece, count)?;
            piece.clear();
            count = 0;
        }
        Ok::<_, io::Error>(())
    };
    let mut feed = |c| {
        if cr {
            push('\n')?;
            cr = false;
            if c == '\n' {
                return Ok(());
            }
        }
        if c == '\r' {
            cr = true;
            Ok(())
        } else {
            push(c)
        }
    };
    let mut buffer = [0; 8192];
    let mut pending = 0;
    loop {
        let read = match input.read(&mut buffer[pending..]) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if read == 0 {
            if pending != 0 {
                feed(char::REPLACEMENT_CHARACTER)?;
            }
            break;
        }
        let end = pending + read;
        pending = 0;
        let mut chunks = buffer[..end].utf8_chunks().peekable();
        while let Some(chunk) = chunks.next() {
            chunk.valid().chars().try_for_each(&mut feed)?;
            let invalid = chunk.invalid();
            if invalid.is_empty() {
                continue;
            }
            if chunks.peek().is_none() && str::from_utf8(invalid).unwrap_err().error_len().is_none()
            {
                pending = invalid.len();
            } else {
                feed(char::REPLACEMENT_CHARACTER)?;
            }
        }
        buffer.copy_within(end - pending..end, 0);
    }
    if cr {
        push('\n')?;
    }
    if !piece.is_empty() {
        emit(&piece, count)?;
    }
    Ok(())
}
