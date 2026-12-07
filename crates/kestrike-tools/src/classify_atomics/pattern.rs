//! A bracket range and a question mark each consume one filename code point, including a surrogate.

use crate::text::Text;

use super::End;

const STAR: u32 = b'*' as u32;
const ANY: u32 = b'?' as u32;
const OPEN: u32 = b'[' as u32;
const CLOSE: u32 = b']' as u32;
const NOT: u32 = b'!' as u32;
const RANGE: u32 = b'-' as u32;

enum Part {
    Star,
    Any,
    Char(u32),
    Set(bool, Vec<(u32, u32)>),
}

pub(super) struct Pattern(Vec<Part>);

fn class(rest: &[u32]) -> Result<Option<(Part, &[u32])>, End> {
    let negated = rest.first() == Some(&NOT);
    let begin = usize::from(negated);
    let search = begin + usize::from(rest.get(begin) == Some(&CLOSE));
    let Some(end) = rest[search..].iter().position(|&c| c == CLOSE) else {
        return Ok(None);
    };
    let end = search + end;
    let mut contents = &rest[begin..end];
    let mut ranges = Vec::new();
    while let Some((&lo, tail)) = contents.split_first() {
        if let [RANGE, hi, tail @ ..] = tail {
            if lo > *hi {
                return Err(End::GlobPattern);
            }
            ranges.push((lo, *hi));
            contents = tail;
        } else {
            ranges.push((lo, lo));
            contents = tail;
        }
    }
    Ok(Some((Part::Set(negated, ranges), &rest[end + 1..])))
}

impl Pattern {
    pub(super) fn new(pattern: &Text) -> Result<Self, End> {
        let codes: Vec<_> = pattern.code_points().collect();
        let mut rest = codes.as_slice();
        let mut parts = Vec::new();
        while let Some((&first, tail)) = rest.split_first() {
            rest = tail;
            parts.push(match first {
                STAR => Part::Star,
                ANY => Part::Any,
                OPEN => match class(rest)? {
                    Some((part, tail)) => {
                        rest = tail;
                        part
                    }
                    None => Part::Char(first),
                },
                _ => Part::Char(first),
            });
        }
        Ok(Self(parts))
    }

    pub(super) fn matches(&self, name: &Text) -> bool {
        let chars: Vec<_> = name.code_points().collect();
        let (mut at, mut part) = (0, 0);
        let mut star = None;
        while at < chars.len() {
            let c = chars[at];
            match self.0.get(part) {
                Some(Part::Star) => {
                    part += 1;
                    star = Some((part, at));
                    continue;
                }
                Some(Part::Any) => (),
                Some(Part::Char(want)) if *want == c => (),
                Some(Part::Set(negated, ranges))
                    if ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi) != *negated => {}
                _ => {
                    let Some((next, end)) = star.as_mut() else {
                        return false;
                    };
                    *end += 1;
                    at = *end;
                    part = *next;
                    continue;
                }
            }
            at += 1;
            part += 1;
        }
        self.0[part..].iter().all(|p| matches!(p, Part::Star))
    }
}
