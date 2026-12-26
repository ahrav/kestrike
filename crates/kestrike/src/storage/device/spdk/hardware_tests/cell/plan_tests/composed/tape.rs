use std::io::{self, BufReader, Read};

use super::cell::ops::Op;
use super::cell::tape::{Header, LINE, Tape};
use super::cell::timed::Row;
use super::cell::tools::{Clock, TAPE};

/// `plain` represents open-section `invalidate` and `replace` rows as version-1 gets. `open` preserves their versions and maps `invalidate` (version 1) to `Op::Invalidate` and `replace` (version 2 or more) to `Op::Fill`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Taped {
    plain: Tape,
    open: Vec<Row>,
}

fn worded(line: &str) -> Option<(Op, u64, String)> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let mut fields = inner.splitn(6, ',');
    let mut field = || fields.next();
    let (offset, word, key, class, version) = (field()?, field()?, field()?, field()?, field()?);
    if field().is_some() {
        return None;
    }
    let number = |text: &str| text.parse::<u64>().ok();
    let (offset, key, class) = (number(offset)?, number(key)?, number(class)?);
    let version = number(version)?;
    let (word, op) = match (word, version) {
        ("\"invalidate\"", 1) => ("invalidate", Op::Invalidate),
        ("\"replace\"", 2..) => ("replace", Op::Fill),
        _ => return None,
    };
    let written = format!("[{offset},\"{word}\",{key},{class},{version}]");
    (written == line).then(|| (op, version, format!("[{offset},\"get\",{key},{class},1]")))
}

const BLOCK: usize = 1 << 16;

struct Reworded<'t, 'c> {
    lines: std::str::SplitInclusive<'t, char>,
    line: &'t [u8],
    get: Vec<u8>,
    sent: usize,
    at: usize,
    most: usize,
    words: Vec<(usize, Op, u64)>,
    clock: Option<Clock<'c>>,
    late: bool,
}

impl<'t> Reworded<'t, '_> {
    fn next(&mut self, line: &'t str) -> io::Result<()> {
        let body = line.strip_suffix('\n').unwrap_or(line);
        (self.line, self.sent) = (line.as_bytes(), 0);
        self.get.clear();
        if body.starts_with("{\"section\":") {
            self.at = 0;
            return Ok(());
        }
        let at = self.at;
        self.at += 1;
        let bounded = body.len() <= LINE && self.words.len() < self.most;
        let Some((op, version, get)) = bounded.then(|| worded(body)).flatten() else {
            return Ok(());
        };
        let short = |_| io::Error::from(io::ErrorKind::OutOfMemory);
        self.words.try_reserve(1).map_err(short)?;
        self.get.try_reserve(line.len()).map_err(short)?;
        self.words.push((at, op, version));
        self.get.extend_from_slice(get.as_bytes());
        self.get.extend_from_slice(&line.as_bytes()[body.len()..]);
        self.line = &[];
        Ok(())
    }
}

impl Read for Reworded<'_, '_> {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        if let Some((clock, limit_us)) = &mut self.clock {
            self.late |= !clock().is_some_and(|now| now < *limit_us);
        }
        if self.late {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut filled = 0;
        while filled < block.len() {
            let pending = match self.sent < self.get.len() {
                true => &self.get[self.sent..],
                false => self.line,
            };
            let taken = pending.len().min(block.len() - filled);
            block[filled..filled + taken].copy_from_slice(&pending[..taken]);
            filled += taken;
            match self.sent < self.get.len() {
                true => self.sent += taken,
                false => self.line = &self.line[taken..],
            }
            if taken == 0 {
                match self.lines.next() {
                    Some(line) => self.next(line)?,
                    None => break,
                }
            }
        }
        Ok(filled)
    }
}

impl Taped {
    pub(super) fn read(text: &str, rows: Option<[u64; 3]>) -> Result<Self, String> {
        Self::timed(text, rows, None)
    }

    pub(super) fn timed(
        text: &str,
        rows: Option<[u64; 3]>,
        clock: Option<Clock<'_>>,
    ) -> Result<Self, String> {
        let most = rows.map_or(usize::MAX, |rows| {
            usize::try_from(rows[1]).unwrap_or(usize::MAX)
        });
        let mut reworded = Reworded {
            lines: text.split_inclusive('\n'),
            line: &[],
            get: Vec::new(),
            sent: 0,
            at: 0,
            most,
            words: Vec::new(),
            clock,
            late: false,
        };
        let tape = match rows {
            Some(rows) => Tape::read(BufReader::with_capacity(BLOCK, &mut reworded), rows),
            None => {
                let mut plain = String::new();
                let read = reworded.read_to_string(&mut plain);
                let read = read.map_err(|error| format!("the tape: {:?}", error.kind()));
                read.and_then(|_| Tape::parse(&plain))
            }
        };
        let late = || format!("{TAPE}: its parse reached the limit");
        if reworded.late {
            return Err(late());
        }
        let tape = tape?;
        let mut open = Vec::new();
        let short = |_| "the tape: no memory for the rows of its open section".to_owned();
        open.try_reserve_exact(tape.open().len()).map_err(short)?;
        open.extend_from_slice(tape.open());
        let Reworded { words, clock, .. } = reworded;
        for (at, op, version) in words {
            let row = open.get_mut(at).ok_or("the tape: a row past its section")?;
            (row.request.op, row.request.version) = (op, version);
        }
        let timely = match clock {
            Some((clock, limit_us)) => clock().is_some_and(|now| now < limit_us),
            None => true,
        };
        match timely {
            true => Ok(Self { plain: tape, open }),
            false => Err(late()),
        }
    }

    pub(super) fn header(&self) -> &Header {
        self.plain.header()
    }

    pub(super) fn load(&self) -> &[Row] {
        self.plain.load()
    }

    pub(super) fn open(&self) -> &[Row] {
        &self.open
    }

    pub(super) fn got(&self, at: usize) -> bool {
        (self.open.get(at)).is_some_and(|row| row.request.op == Op::Get)
    }

    pub(super) fn rate(&self) -> u64 {
        self.plain.rate()
    }

    pub(super) fn saturation(&self) -> &[Row] {
        self.plain.saturation()
    }
}
