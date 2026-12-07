//! Console pieces count Unicode scalar values after newline translation. A read boundary can split
//! a UTF-8 sequence, a CRLF pair, or a piece.

use std::io::{self, Read};

use super::LINE_CHARS;

/// Emits each piece, including its final line feed if present. EOF completes a pending piece;
/// a read error drops it. A consumer error stops further reads.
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
    let mut buffer = [0; 8192];
    let mut pending = 0;
    loop {
        let read = input.read(&mut buffer[pending..])?;
        let end = pending + read;
        let mut bytes = &buffer[..end];
        while !bytes.is_empty() {
            let (text, invalid) = match str::from_utf8(bytes) {
                Ok(text) => (text, Some(0)),
                Err(error) => (
                    str::from_utf8(&bytes[..error.valid_up_to()]).expect("validated prefix"),
                    error.error_len(),
                ),
            };
            bytes = &bytes[text.len()..];
            let skip = invalid.or_else(|| (read == 0).then_some(bytes.len()));
            let replacement = skip.filter(|&n| n > 0).map(|_| char::REPLACEMENT_CHARACTER);
            for c in text.chars().chain(replacement) {
                if cr {
                    push('\n')?;
                    cr = false;
                    if c == '\n' {
                        continue;
                    }
                }
                if c == '\r' {
                    cr = true;
                } else {
                    push(c)?;
                }
            }
            let Some(skip) = skip else { break };
            bytes = &bytes[skip..];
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
