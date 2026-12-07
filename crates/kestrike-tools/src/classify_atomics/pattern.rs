//! A bracket range and a question mark each consume one filename code point, including a surrogate.

use crate::text::Text;

#[derive(Debug)]
enum Part {
    Star,
    Any,
    Char(u32),
    Set(bool, Vec<(u32, u32)>),
}

pub(super) struct Pattern(Vec<Part>);

impl Pattern {
    pub(super) fn new(pattern: &Text) -> Self {
        let codes: Vec<_> = pattern.code_points().collect();
        let mut rest = codes.as_slice();
        let mut parts = Vec::new();
        while let Some((&first, tail)) = rest.split_first() {
            rest = tail;
            parts.push(match first {
                42 => Part::Star,
                63 => Part::Any,
                91 => {
                    let negated = rest.first() == Some(&33);
                    let begin = usize::from(negated);
                    let search = begin + usize::from(rest.get(begin) == Some(&93));
                    if let Some(end) = rest[search..].iter().position(|&c| c == 93) {
                        let end = search + end;
                        let mut class = &rest[begin..end];
                        let mut ranges = Vec::new();
                        while let Some((&c, tail)) = class.split_first() {
                            if let [45, upper, tail @ ..] = tail {
                                ranges.push((c, *upper));
                                class = tail;
                            } else {
                                ranges.push((c, c));
                                class = tail;
                            }
                        }
                        rest = &rest[end + 1..];
                        Part::Set(negated, ranges)
                    } else {
                        Part::Char(first)
                    }
                }
                _ => Part::Char(first),
            });
        }
        Self(parts)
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
