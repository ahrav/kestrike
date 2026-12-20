//! [`First`] finds, in a stream that arrives in pieces, the first line that starts with a prefix
//! and says whether that line is the expected one. A line ends at a line feed or, where it holds
//! a byte, at the stream's end. The reader keeps the head of one line at a time, one byte more
//! than the longer of the prefix and the expected line, so a line of any length costs that much
//! memory and a longer line never equals the expected one.

/// What [`First`] found in a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// No line of the stream starts with the prefix.
    None,
    /// The first line that starts with the prefix is another line than the expected one.
    Other,
    /// The first line that starts with the prefix is the expected line, byte for byte.
    Line,
}

pub(super) struct First<'a> {
    prefix: &'a [u8],
    line: &'a [u8],
    /// The first bytes of the line being read, at most [`First::kept`] of them.
    head: Vec<u8>,
    /// Whether the line being read holds a byte.
    begun: bool,
    /// Whether the first line that starts with the prefix equals `line`; `None` ahead of it.
    equal: Option<bool>,
}

impl<'a> First<'a> {
    pub(super) fn new(prefix: &'a [u8], line: &'a [u8]) -> Self {
        Self {
            prefix,
            line,
            head: Vec::new(),
            begun: false,
            equal: None,
        }
    }

    /// One byte more than the longer of the prefix and the expected line: a head of this length
    /// shows whether its line starts with the prefix and differs from the expected line by its
    /// length alone.
    fn kept(&self) -> usize {
        self.prefix.len().max(self.line.len()) + 1
    }

    /// `take` reads the next `bytes` of the stream. Behind the first line that starts with the
    /// prefix it reads nothing.
    pub(super) fn take(&mut self, bytes: &[u8]) {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.equal.is_some() {
                return;
            }
            let (body, ended) = match piece.split_last() {
                Some((b'\n', body)) => (body, true),
                _ => (piece, false),
            };
            let room = self.kept().saturating_sub(self.head.len());
            self.head.extend_from_slice(&body[..body.len().min(room)]);
            self.begun |= !body.is_empty();
            if ended {
                self.close();
            }
        }
    }

    /// `close` ends the line being read and judges it where it starts with the prefix.
    fn close(&mut self) {
        if self.head.starts_with(self.prefix) {
            self.equal = Some(self.head == self.line);
        }
        self.head.clear();
        self.begun = false;
    }

    /// `end` closes the stream: a last line with no line feed counts where it holds a byte.
    pub(super) fn end(mut self) -> Found {
        if self.equal.is_none() && self.begun {
            self.close();
        }
        match self.equal {
            None => Found::None,
            Some(false) => Found::Other,
            Some(true) => Found::Line,
        }
    }
}

#[cfg(test)]
#[path = "first_tests.rs"]
mod tests;
