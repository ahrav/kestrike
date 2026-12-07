//! Console pieces count Unicode scalar values after newline translation. A read boundary can split
//! a UTF-8 sequence, a CRLF pair, or a piece.

use std::io::{self, Read};

use super::LINE_CHARS;

/// Decodes UTF-8 with U+FFFD for malformed sequences. An incomplete suffix of up to three bytes
/// waits for the next read and becomes one U+FFFD at EOF. CR and CRLF each become LF. A piece ends
/// at LF or the [`LINE_CHARS`]th scalar, including any LF, whichever comes first.
///
/// # Errors
///
/// Interrupted reads retry with the same decoder state. A terminal read error drops the unfinished
/// piece. A consumer error stops delivery immediately, including when EOF completes the last piece.
pub fn decode_console(
    mut input: impl Read,
    mut emit: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<()> {
    let mut piece = String::new();
    let mut count = 0;
    let mut cr = false;
    let mut push = |c| {
        piece.push(c);
        count += 1;
        if c == '\n' || count == LINE_CHARS {
            emit(&piece)?;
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
        let end = pending + read;
        let mut bytes = &buffer[..end];
        while !bytes.is_empty() {
            match str::from_utf8(bytes) {
                Ok(text) => {
                    text.chars().try_for_each(&mut feed)?;
                    bytes = &[];
                }
                Err(e) => {
                    let (prefix, tail) = bytes.split_at(e.valid_up_to());
                    str::from_utf8(prefix)
                        .expect("validated prefix")
                        .chars()
                        .try_for_each(&mut feed)?;
                    bytes = tail;
                    match e.error_len() {
                        Some(n) => bytes = &tail[n..],
                        None if read == 0 => bytes = &[],
                        None => break,
                    }
                    feed(char::REPLACEMENT_CHARACTER)?;
                }
            }
        }
        pending = bytes.len();
        if read == 0 {
            break;
        }
        buffer.copy_within(end - pending..end, 0);
    }
    if cr {
        push('\n')?;
    }
    if !piece.is_empty() {
        emit(&piece)?;
    }
    Ok(())
}
