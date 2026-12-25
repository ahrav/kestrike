use super::cell::ops::Op;
use super::cell::tape::{Header, Tape};
use super::cell::timed::Row;

/// `plain` represents open-section `invalidate` and `replace` rows as version-1 gets. `open` preserves their versions and maps `invalidate` (version 1) to `Op::Invalidate` and `replace` (version 2 or more) to `Op::Fill`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Taped {
    plain: Tape,
    open: Vec<Row>,
}

fn worded(line: &str) -> Option<(Op, u64, String)> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let [offset, word, key, class, version] = value.as_array()?.as_slice() else {
        return None;
    };
    let (offset, key, class) = (offset.as_u64()?, key.as_u64()?, class.as_u64()?);
    let version = version.as_u64()?;
    let (word, op) = match (word.as_str()?, version) {
        ("invalidate", 1) => ("invalidate", Op::Invalidate),
        ("replace", 2..) => ("replace", Op::Fill),
        _ => return None,
    };
    let written = format!("[{offset},\"{word}\",{key},{class},{version}]");
    (written == line).then(|| (op, version, format!("[{offset},\"get\",{key},{class},1]")))
}

impl Taped {
    pub(super) fn read(text: &str, rows: Option<[u64; 3]>) -> Result<Self, String> {
        let mut plain = String::new();
        let short = |_| "the tape: no memory for its text".to_owned();
        plain.try_reserve(text.len()).map_err(short)?;
        let mut words = Vec::new();
        let (mut open, mut at) = (false, 0usize);
        for line in text.split_inclusive('\n') {
            let body = line.strip_suffix('\n').unwrap_or(line);
            if body.starts_with("{\"section\":") {
                (open, at) = (body.starts_with("{\"section\":\"open\""), 0);
                plain.push_str(line);
                continue;
            }
            match worded(body).filter(|_| open) {
                Some((op, version, get)) => {
                    words.push((at, op, version));
                    plain.push_str(&get);
                    plain.push_str(&line[body.len()..]);
                }
                None => plain.push_str(line),
            }
            at += 1;
        }
        let tape = match rows {
            Some(rows) => Tape::read(plain.as_bytes(), rows)?,
            None => Tape::parse(&plain)?,
        };
        drop(plain);
        let mut open = tape.open().to_vec();
        for (at, op, version) in words {
            let row = open.get_mut(at).ok_or("the tape: a row past its section")?;
            (row.request.op, row.request.version) = (op, version);
        }
        Ok(Self { plain: tape, open })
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
