//! The first error Python 3.9 raises when it decodes bytes as UTF-8 and reads the text with
//! `json.loads` under a hook that refuses a member named twice, with the words of `str(error)`.
//!
//! The scan follows the interpreter's C scanner token by token and records each `Fault::Decode` with
//! the scanner's message at a byte offset, which [`words`] converts to the code point offset, the line
//! and the column. `levels` is the number of interpreter call levels the scanner has left at its
//! start: each open array or object takes one, the hook takes one more while an object closes, raising
//! the hook's `ValueError` takes two, and raising a `JSONDecodeError` inside a container takes three.
//! A step past `levels` is the interpreter's `RecursionError`.
//!
//! The scan holds each array and object it is inside as an [`Open`] entry: the outermost
//! [`INLINE`] on its frame and the others on the heap. Its call depth is the same for every text,
//! and a text nested within `INLINE` levels takes no reservation for its nesting. Where the heap
//! refuses a place for an entry, the scan continues with every entry in one frame of
//! [`MAX_DEPTH`] entries, so the refusal changes no result. The scan's other reservations are
//! those for names, name sets and member spans. A budget above `MAX_DEPTH` reads as `MAX_DEPTH`.

use std::collections::{HashSet, TryReserveError};
use std::ops::Range;

/// Byte ranges of a top-level member's quoted name and value in the validated UTF-8 input.
pub(super) type MemberSpan = (Range<usize>, Range<usize>);

use crate::json::{MAX_DEPTH, Text};
use crate::python;
use crate::text::try_format;
use crate::tools::chaos_validate_contract::fallible;

/// The digits of the longest integer the interpreter converts.
const DIGITS: usize = 4300;

const VALUE: &str = "Expecting value";
const NAME: &str = "Expecting property name enclosed in double quotes";
const COLON: &str = "Expecting ':' delimiter";
const COMMA: &str = "Expecting ',' delimiter";
const CONTROL: &str = "Invalid control character at";
const UNTERMINATED: &str = "Unterminated string starting at";
const ESCAPE: &str = "Invalid \\escape";
const HEX: &str = "Invalid \\uXXXX escape";

/// What the interpreter raises on a text.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fault {
    /// `Decode` stores the `JSONDecodeError` message and the byte offset that [`words`] converts to a
    /// code point offset.
    Decode(&'static str, usize),
    /// A `RecursionError`.
    Deep,
    /// A `ValueError` for an integer of this many digits.
    Digits(usize),
    /// The hook's `ValueError` for the member name that stands twice.
    Repeated(Text),
    /// A `MemoryError`: a reservation for a name, the name set or a field span failed.
    Memory,
}

/// `words` gives `str(error)` of `fault` raised on `text`: a `JSONDecodeError` names its line, its
/// column and its offset in code points.
pub(super) fn words(text: &str, fault: &Fault) -> Result<String, TryReserveError> {
    match fault {
        Fault::Decode(message, at) => {
            let before = &text[..*at];
            let position = before.chars().count();
            let line = before.matches('\n').count() + 1;
            let column = before
                .rsplit('\n')
                .next()
                .map_or(0, |tail| tail.chars().count())
                + 1;
            try_format(format_args!(
                "{message}: line {line} column {column} (char {position})"
            ))
        }
        Fault::Deep => try_format(format_args!(
            "the document nests deeper than the parser reads"
        )),
        Fault::Digits(digits) => try_format(format_args!(
            "Exceeds the limit ({DIGITS}) for integer string conversion: value has {digits} digits; \
             use sys.set_int_max_str_digits() to increase the limit"
        )),
        Fault::Repeated(name) => repeated_words(name),
        Fault::Memory => Ok(String::new()),
    }
}

pub(super) fn repeated_words(name: &Text) -> Result<String, TryReserveError> {
    let shown = python::try_quoted_3_9(&name.try_prefix(80)?)?;
    try_format(format_args!(
        "the member {shown} stands twice in one object"
    ))
}

struct Scan<'a> {
    s: &'a [u8],
    levels: usize,
}

/// An array or an object the scan is inside.
enum Open {
    Array,
    Object(Members),
}

/// The open containers a scan holds on its frame. A text nested deeper holds the others on the
/// heap.
const INLINE: usize = 3;

/// The arrays and objects a walk is inside, outermost first: `open` entries, of which `first`
/// holds as many as it has places and `rest` the others. Each place of `first` past them holds
/// [`Open::Array`].
struct Held<'a> {
    first: &'a mut [Open],
    rest: Vec<Open>,
    open: usize,
    /// The bytes of the quoted name and the start of the value of the member the walk is inside,
    /// where the outermost container is an object.
    member: (Range<usize>, usize),
}

impl Held<'_> {
    /// `opens` makes a place for one more container, in `first` or in `rest` behind a
    /// reservation, and gives that place, which holds an array. It gives no place, and opens
    /// nothing, where the reservation is refused.
    fn opens(&mut self) -> Option<&mut Open> {
        if self.open >= self.first.len() {
            fallible(|| self.rest.try_reserve(1)).ok()?;
            self.rest.push(Open::Array);
        }
        self.open += 1;
        self.top()
    }

    /// The innermost open container.
    fn top(&mut self) -> Option<&mut Open> {
        let top = self.open.checked_sub(1)?;
        Some(match top.checked_sub(self.first.len()) {
            None => &mut self.first[top],
            Some(spilled) => &mut self.rest[spilled],
        })
    }

    /// The members of the innermost open container, which the caller has seen to be an object:
    /// the walk scans a member's name and a member's end inside an open object alone.
    fn members(&mut self) -> &mut Members {
        match self.top() {
            Some(Open::Object(members)) => members,
            _ => unreachable!("the innermost open container is an object"),
        }
    }

    /// `shut` closes the innermost open container and releases what it holds.
    fn shut(&mut self) {
        self.open -= 1;
        match self.first.get_mut(self.open) {
            Some(slot) => *slot = Open::Array,
            None => drop(self.rest.pop()),
        }
    }
}

/// Where a walk stands between two of its steps.
enum Step {
    /// A value starts at this offset inside the open containers.
    Starts(usize),
    /// A member's name starts at this offset in the innermost open container, an object.
    Named(usize),
    /// A value is complete, and this is the offset behind it.
    Ended(usize),
    /// The innermost open container closed, and this is the offset behind it.
    Closed(usize),
    /// The container that opens at this offset has no place among the open containers.
    Outgrown(usize),
}

/// The names an open object has had, which the scan holds between two of its members.
#[derive(Default)]
struct Members {
    /// `names` stores member names as code points. The scan represents each name after the first
    /// repeat as the empty name.
    names: HashSet<Vec<u32>>,
    /// The first name that stood twice.
    twice: Option<Vec<u32>>,
}

const fn space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn hex4(digits: Option<&[u8]>) -> Option<u32> {
    digits?.iter().try_fold(0u32, |code, &digit| {
        Some((code << 4) | char::from(digit).to_digit(16)?)
    })
}

impl Scan<'_> {
    fn skip(&self, mut at: usize) -> usize {
        while self.s.get(at).is_some_and(|&byte| space(byte)) {
            at += 1;
        }
        at
    }

    /// The `JSONDecodeError` the scanner raises with `open` containers open, or the
    /// `RecursionError` that takes its place when `open + 3 > self.levels`.
    fn raised(&self, message: &'static str, at: usize, open: usize) -> Fault {
        match open + 3 > self.levels {
            true => Fault::Deep,
            false => Fault::Decode(message, at),
        }
    }

    /// `scalar` scans the string, constant or number at `at`, inside `open` containers, and gives
    /// the offset behind it.
    fn scalar(&self, at: usize, open: usize) -> Result<usize, Fault> {
        let rest = self.s.get(at..).unwrap_or_default();
        let constant = |word: &[u8]| rest.starts_with(word).then_some(at + word.len());
        // The scanner converts `NaN`, `Infinity` and `-Infinity` through a call, which takes one
        // call level.
        let called = |word: &[u8]| match constant(word) {
            Some(_) if open + 1 > self.levels => Err(Fault::Deep),
            found => Ok(found),
        };
        let found = match rest.first() {
            None => return Err(Fault::Decode(VALUE, at)),
            Some(b'"') => return self.string(at + 1, open, None),
            Some(b'n') => constant(b"null"),
            Some(b't') => constant(b"true"),
            Some(b'f') => constant(b"false"),
            Some(b'N') => called(b"NaN")?,
            Some(b'I') => called(b"Infinity")?,
            Some(b'-') => called(b"-Infinity")?,
            Some(_) => None,
        };
        match found {
            Some(next) => Ok(next),
            None => self.number(at),
        }
    }

    fn number(&self, start: usize) -> Result<usize, Fault> {
        let s = self.s;
        let digit = |at: usize| s.get(at).is_some_and(u8::is_ascii_digit);
        let is = |at: usize, bytes: &[u8]| s.get(at).is_some_and(|byte| bytes.contains(byte));
        let mut at = start + usize::from(s[start] == b'-');
        let first = at;
        match s.get(at) {
            Some(b'1'..=b'9') => {
                while digit(at) {
                    at += 1;
                }
            }
            Some(b'0') => at += 1,
            _ => return Err(Fault::Decode(VALUE, start)),
        }
        let whole = at - first;
        let mut float = false;
        if is(at, b".") && digit(at + 1) {
            float = true;
            at += 2;
            while digit(at) {
                at += 1;
            }
        }
        if is(at, b"eE") && at + 1 < s.len() {
            let exponent = at;
            at += 1;
            if is(at, b"+-") && at + 1 < s.len() {
                at += 1;
            }
            while digit(at) {
                at += 1;
            }
            match s[at - 1].is_ascii_digit() {
                true => float = true,
                false => at = exponent,
            }
        }
        match !float && whole > DIGITS {
            true => Err(Fault::Digits(whole)),
            false => Ok(at),
        }
    }

    /// `string` scans from `begin`, the byte behind the opening quote, to the byte behind the closing
    /// one. When `out` is `Some`, `string` appends the decoded code points to the supplied vector.
    fn string(
        &self,
        begin: usize,
        open: usize,
        mut out: Option<&mut Vec<u32>>,
    ) -> Result<usize, Fault> {
        let s = self.s;
        let mut end = begin;
        loop {
            let plain = s[end..]
                .iter()
                .position(|&byte| matches!(byte, b'"' | b'\\' | ..=0x1f));
            let Some(next) = plain.map(|length| end + length) else {
                return Err(self.raised(UNTERMINATED, begin - 1, open));
            };
            if s[next] <= 0x1f {
                return Err(self.raised(CONTROL, next, open));
            }
            if let Some(out) = out.as_mut() {
                let chunk = std::str::from_utf8(&s[end..next]).unwrap_or_default();
                fallible(|| out.try_reserve(chunk.len())).map_err(|_| Fault::Memory)?;
                out.extend(chunk.chars().map(u32::from));
            }
            if s[next] == b'"' {
                return Ok(next + 1);
            }
            let Some(&escape) = s.get(next + 1) else {
                return Err(self.raised(UNTERMINATED, begin - 1, open));
            };
            let code = if escape == b'u' {
                let first = next + 2;
                end = first + 4;
                if end >= s.len() {
                    return Err(self.raised(HEX, first - 1, open));
                }
                let mut code =
                    hex4(s.get(first..end)).ok_or_else(|| self.raised(HEX, end - 5, open))?;
                let paired = (0xd800..0xdc00).contains(&code)
                    && end + 6 < s.len()
                    && s[end..].starts_with(b"\\u");
                if paired {
                    let low = hex4(s.get(end + 2..end + 6))
                        .ok_or_else(|| self.raised(HEX, end + 1, open))?;
                    if (0xdc00..0xe000).contains(&low) {
                        code = 0x1_0000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                        end += 6;
                    }
                }
                code
            } else {
                end = next + 2;
                match escape {
                    b'"' | b'\\' | b'/' => u32::from(escape),
                    b'b' => 0x08,
                    b'f' => 0x0c,
                    b'n' => 0x0a,
                    b'r' => 0x0d,
                    b't' => 0x09,
                    _ => return Err(self.raised(ESCAPE, next, open)),
                }
            };
            if let Some(out) = out.as_mut() {
                fallible(|| out.try_reserve(1)).map_err(|_| Fault::Memory)?;
                out.push(code);
            }
        }
    }

    /// `nested` scans the array or object that opens at `at` as the text's outermost value and
    /// gives the offset behind it. Where that value is an object and `spans` is given, `nested`
    /// appends the spans of each of its members in document order.
    ///
    /// The [`INLINE`] entries stand in this frame, which a text that is one scalar never enters:
    /// `nested` is never inlined.
    #[inline(never)]
    fn nested(&self, at: usize, spans: Option<&mut Vec<MemberSpan>>) -> Result<usize, Fault> {
        let mut inline = [const { Open::Array }; INLINE];
        let mut held = Held {
            first: &mut inline,
            rest: Vec::new(),
            open: 0,
            member: (0..0, 0),
        };
        self.walk(at, &mut held, spans)
    }

    /// `walk` scans from `at`, the start of a value inside the open containers of `held`, to the
    /// offset behind the outermost value. Where that value is an object and `spans` is given,
    /// `walk` appends the spans of each of its members in document order.
    ///
    /// A value that starts is a scalar or an empty container, which is complete, or it opens a
    /// container, whose first value starts. A complete value closes its container, which is
    /// then complete in its turn, or stands before the container's next value. The walk ends
    /// behind a complete value that no container holds.
    fn walk(
        &self,
        at: usize,
        held: &mut Held<'_>,
        mut spans: Option<&mut Vec<MemberSpan>>,
    ) -> Result<usize, Fault> {
        let mut step = Ok(Step::Starts(at));
        loop {
            step = match step? {
                Step::Starts(at) => match self.s.get(at) {
                    Some(b'[') if held.open + 1 > self.levels => Err(Fault::Deep),
                    Some(b'[') => {
                        let first = self.skip(at + 1);
                        if self.s.get(first) == Some(&b']') {
                            Ok(Step::Ended(first + 1))
                        } else if held.opens().is_some() {
                            Ok(Step::Starts(first))
                        } else {
                            Ok(Step::Outgrown(at))
                        }
                    }
                    Some(b'{') => self.object(at, held),
                    _ => self.scalar(at, held.open).map(Step::Ended),
                },
                Step::Named(at) => self.name(at, held),
                Step::Ended(end) => match held.top() {
                    None => return Ok(end),
                    Some(Open::Array) => {
                        let at = self.skip(end);
                        match self.s.get(at) {
                            Some(b']') => Ok(Step::Closed(at + 1)),
                            Some(b',') => Ok(Step::Starts(self.skip(at + 1))),
                            _ => Err(self.raised(COMMA, at, held.open)),
                        }
                    }
                    Some(Open::Object(_)) => self.member(end, held, spans.as_deref_mut()),
                },
                Step::Closed(end) => {
                    held.shut();
                    Ok(Step::Ended(end))
                }
                Step::Outgrown(at) => return self.framed(at, held, spans),
            };
        }
    }

    /// `object` scans the object that opens at `at` to its close, where it is empty, or to its
    /// first member's name, with the object open in `held`.
    fn object(&self, at: usize, held: &mut Held<'_>) -> Result<Step, Fault> {
        let level = held.open + 1;
        if level > self.levels {
            return Err(Fault::Deep);
        }
        let first = self.skip(at + 1);
        if self.s.get(first) == Some(&b'}') {
            return Ok(Step::Ended(self.closed(first, level, None)?));
        }
        let Some(place) = held.opens() else {
            return Ok(Step::Outgrown(at));
        };
        *place = Open::Object(Members::default());
        Ok(Step::Named(first))
    }

    /// `member` records the member whose value ends at `end` in the innermost open container, an
    /// object, and scans to the close of the object or to its next member's name.
    fn member(
        &self,
        end: usize,
        held: &mut Held<'_>,
        spans: Option<&mut Vec<MemberSpan>>,
    ) -> Result<Step, Fault> {
        let open = held.open;
        if open == 1
            && let Some(spans) = spans
        {
            fallible(|| spans.try_reserve(1)).map_err(|_| Fault::Memory)?;
            spans.push((held.member.0.clone(), held.member.1..end));
        }
        let at = self.skip(end);
        match self.s.get(at) {
            Some(b'}') => {
                let twice = held.members().twice.take();
                Ok(Step::Closed(self.closed(at, open, twice)?))
            }
            Some(b',') => Ok(Step::Named(self.skip(at + 1))),
            _ => Err(self.raised(COMMA, at, open)),
        }
    }

    /// `framed` continues the walk at `at`, where a container opens that `held` has no place
    /// for, with every open container in one frame of [`MAX_DEPTH`] entries. The budget is at
    /// most `MAX_DEPTH` levels, so each container the walk opens from here has a place in that
    /// frame. The frame stands in no other function's frame: `framed` is never inlined.
    #[inline(never)]
    fn framed(
        &self,
        at: usize,
        held: &mut Held<'_>,
        spans: Option<&mut Vec<MemberSpan>>,
    ) -> Result<usize, Fault> {
        let mut frame = [const { Open::Array }; MAX_DEPTH];
        let inline = held.first.iter_mut();
        let moved = inline
            .map(|entry| std::mem::replace(entry, Open::Array))
            .chain(std::mem::take(&mut held.rest));
        for (place, entry) in frame.iter_mut().zip(moved) {
            *place = entry;
        }
        let mut held = Held {
            first: &mut frame,
            rest: Vec::new(),
            open: held.open,
            member: held.member.clone(),
        };
        self.walk(at, &mut held, spans)
    }

    /// `name` scans a member's quoted name at `at` and the colon behind it, in the innermost open
    /// container, an object. It records the name among the object's names and gives the start
    /// of the member's value.
    fn name(&self, at: usize, held: &mut Held<'_>) -> Result<Step, Fault> {
        let open = held.open;
        if self.s.get(at) != Some(&b'"') {
            return Err(self.raised(NAME, at, open));
        }
        let members = held.members();
        let mut name = Vec::new();
        let wanted = members.twice.is_none().then_some(&mut name);
        let end = self.string(at + 1, open, wanted)?;
        if members.twice.is_none() && members.names.contains(&name) {
            members.twice = Some(name);
        } else {
            fallible(|| members.names.try_reserve(1)).map_err(|_| Fault::Memory)?;
            members.names.insert(name);
        }
        let colon = self.skip(end);
        if self.s.get(colon) != Some(&b':') {
            return Err(self.raised(COLON, colon, open));
        }
        let value = self.skip(colon + 1);
        if open == 1 {
            held.member = (at..end, value);
        }
        Ok(Step::Starts(value))
    }

    /// Closing an object consumes one additional call level for the hook.
    fn closed(&self, at: usize, open: usize, twice: Option<Vec<u32>>) -> Result<usize, Fault> {
        let hook = 1 + usize::from(twice.is_some());
        if open + hook > self.levels {
            return Err(Fault::Deep);
        }
        let Some(points) = twice else {
            return Ok(at + 1);
        };
        let mut name = Text::new();
        let bytes = points
            .iter()
            .map(|&p| char::from_u32(p).map_or(3, char::len_utf8))
            .sum();
        fallible(|| name.try_reserve(bytes)).map_err(|_| Fault::Memory)?;
        for point in points {
            name.push_code_point(point)
                .expect("the scanner read a code point");
        }
        Err(Fault::Repeated(name))
    }
}

/// `fault` gives what the interpreter raises on `text` with `levels` call levels left, or `None` for a
/// text it reads.
pub(super) fn fault(text: &str, levels: usize) -> Option<Fault> {
    scan(text, levels, None).err()
}

/// Validate the whole text with the same error order as `fault`. For an object, return
/// each member's spans in document order; a valid scalar or array gives `None`.
pub(super) fn members(text: &str, levels: usize) -> Result<Option<Vec<MemberSpan>>, Fault> {
    let mut spans = Vec::new();
    Ok(scan(text, levels, Some(&mut spans))?.then_some(spans))
}

fn scan(text: &str, levels: usize, spans: Option<&mut Vec<MemberSpan>>) -> Result<bool, Fault> {
    if text.starts_with('\u{feff}') {
        let message = "Unexpected UTF-8 BOM (decode using utf-8-sig)";
        return Err(Fault::Decode(message, 0));
    }
    let scan = Scan {
        s: text.as_bytes(),
        levels: levels.min(MAX_DEPTH),
    };
    let at = scan.skip(0);
    let object = scan.s.get(at) == Some(&b'{');
    let behind = match scan.s.get(at) {
        Some(b'[' | b'{') => scan.nested(at, spans),
        _ => scan.scalar(at, 0),
    };
    let end = scan.skip(behind?);
    if end != text.len() {
        return Err(Fault::Decode("Extra data", end));
    }
    Ok(object)
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
