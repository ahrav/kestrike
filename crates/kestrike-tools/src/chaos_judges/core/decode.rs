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
//! The scan holds one [`Open`] entry for each open, nonempty array or object: the outermost
//! [`INLINE`] in its frame and the others on the heap. An empty array or object counts toward
//! `levels` alone. When all entries fit, the scan uses constant call depth. When the heap
//! refuses a place for an entry, the scan reads the text again from its start. The second
//! reading uses [`Scan::members`] when the caller requests an object's member spans and
//! [`Scan::term`] otherwise, and calls `term` once for each level. The reservation for an
//! entry runs inside [`unyielding`], so its refusal keeps the decision reserve. Before the
//! second reading, the walk calls [`yielded_to_stack`], which releases a mapped reserve and sets
//! the flag that `short` reads when the soft `RLIMIT_AS` limit is finite or `getrlimit` fails.
//! The reservations for names, name sets, member spans and a repeated name's text run inside
//! [`fallible`]. If any of these reservations fails, the scan returns [`Fault::Memory`]. On
//! the second reading, the scan repeats
//! them. Where requests are refused by their size, both readings meet the same refusals, so the
//! text's result is one. Where a limit on the sum of the address space refuses them, the entries
//! on the heap and the first reading's reservations take space from the reservations behind them,
//! and the result follows the requests this scan makes.

use std::collections::{HashSet, TryReserveError};
use std::ops::Range;

/// Byte ranges of a top-level member's quoted name and value in the validated UTF-8 input.
pub(super) type MemberSpan = (Range<usize>, Range<usize>);

use crate::json::{MAX_DEPTH, Text};
use crate::python;
use crate::text::try_format;
use crate::tools::chaos_validate_contract::{fallible, unyielding, yielded_to_stack};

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
    /// A `MemoryError`: a reservation failed for a name, a name set, a member span, a repeated
    /// name's text or the run record's field index.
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

/// The number of [`Open`] entries a scan holds in its frame. The scan holds each further
/// entry on the heap.
const INLINE: usize = 3;

#[cfg(all(test, target_os = "linux"))]
pub(super) const ENTRY: usize = size_of::<Open>();

/// The arrays and objects a walk is inside, outermost first: `open` entries, the first
/// [`INLINE`] in `first` and the others in `rest`. Each place of `first` past the open entries
/// holds [`Open::Array`].
struct Held<'a> {
    first: &'a mut [Open],
    rest: Vec<Open>,
    open: usize,
    /// The bytes of the quoted name and the start of the value of the member the walk is inside,
    /// where the outermost container is an object.
    member: (Range<usize>, usize),
}

impl Held<'_> {
    /// `opens` returns a slot initialized to [`Open::Array`], using `first` while space remains
    /// and reserving space in `rest` otherwise. If the reservation fails, `opens` returns `None`
    /// and preserves the entries and the decision reserve.
    fn opens(&mut self) -> Option<&mut Open> {
        if self.open >= self.first.len() {
            unyielding(|| self.rest.try_reserve(1)).ok()?;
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
    /// The heap refused a place for the container that opens here.
    Refused,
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

    /// `term` scans the value at `at`, inside `open` containers, and gives the offset behind it.
    /// It calls [`Scan::members`] or [`Scan::array`] for a container, and they call `term` for
    /// each value, so this scan holds no [`Open`] entry, reserves nothing for nesting and takes
    /// stack for each level. When [`Scan::nested`] returns `None`, the second reading starts in
    /// `term`, or in [`Scan::members`] for an object's member spans.
    fn term(&self, at: usize, open: usize) -> Result<usize, Fault> {
        match self.s.get(at) {
            Some(b'{' | b'[') if open + 1 > self.levels => Err(Fault::Deep),
            Some(b'{') => self.members(at + 1, open + 1, None),
            Some(b'[') => self.array(at + 1, open + 1),
            _ => self.scalar(at, open),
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

    /// `members` scans the object whose first name or close stands at `begin`, the innermost of
    /// `open` containers, with a call of [`Scan::term`] for each member's value, and gives the
    /// offset behind its close. Where `spans` is given, it appends the spans of each member.
    fn members(
        &self,
        begin: usize,
        open: usize,
        mut spans: Option<&mut Vec<MemberSpan>>,
    ) -> Result<usize, Fault> {
        let s = self.s;
        let mut at = self.skip(begin);
        let mut names = HashSet::new();
        let mut twice = None;
        if s.get(at) != Some(&b'}') {
            loop {
                if s.get(at) != Some(&b'"') {
                    return Err(self.raised(NAME, at, open));
                }
                let mut name = Vec::new();
                let wanted = twice.is_none().then_some(&mut name);
                let start = at;
                let end = self.string(at + 1, open, wanted)?;
                at = self.skip(end);
                if twice.is_none() && names.contains(&name) {
                    twice = Some(name);
                } else {
                    fallible(|| names.try_reserve(1)).map_err(|_| Fault::Memory)?;
                    names.insert(name);
                }
                if s.get(at) != Some(&b':') {
                    return Err(self.raised(COLON, at, open));
                }
                let first = self.skip(at + 1);
                let last = self.term(first, open)?;
                if let Some(spans) = spans.as_deref_mut() {
                    fallible(|| spans.try_reserve(1)).map_err(|_| Fault::Memory)?;
                    spans.push((start..end, first..last));
                }
                at = self.skip(last);
                match s.get(at) {
                    Some(b'}') => break,
                    Some(b',') => at = self.skip(at + 1),
                    _ => return Err(self.raised(COMMA, at, open)),
                }
            }
        }
        self.closed(at, open, twice)
    }

    /// `array` scans the array whose first value or close stands at `begin`, the innermost of
    /// `open` containers, with a call of [`Scan::term`] for each value, and gives the offset
    /// behind its close.
    fn array(&self, begin: usize, open: usize) -> Result<usize, Fault> {
        let s = self.s;
        let mut at = self.skip(begin);
        if s.get(at) != Some(&b']') {
            loop {
                at = self.skip(self.term(at, open)?);
                match s.get(at) {
                    Some(b']') => break,
                    Some(b',') => at = self.skip(at + 1),
                    _ => return Err(self.raised(COMMA, at, open)),
                }
            }
        }
        Ok(at + 1)
    }

    /// `nested` scans the array or object that opens at `at` as the text's outermost value and
    /// gives the offset behind it, or no offset where the heap refuses a place for an open
    /// container. Where that value is an object and `spans` is given, `nested` appends the spans
    /// of each of its members in document order, and leaves `spans` empty and without a buffer
    /// when `nested` returns `Ok(None)`.
    ///
    /// The [`INLINE`] entries stand in this frame, which a text that is one scalar never enters:
    /// `nested` is never inlined.
    #[inline(never)]
    fn nested(
        &self,
        at: usize,
        spans: Option<&mut Vec<MemberSpan>>,
    ) -> Result<Option<usize>, Fault> {
        let mut inline = [const { Open::Array }; INLINE];
        let mut held = Held {
            first: &mut inline,
            rest: Vec::new(),
            open: 0,
            member: (0..0, 0),
        };
        self.walk(at, &mut held, spans)
    }

    /// `walk` processes [`Step`] values in one loop at a constant call depth, from the value at
    /// `at` to the offset behind the outermost value. When the heap refuses a place for a
    /// container, `walk` empties `spans`, releases their buffer, calls [`yielded_to_stack`] and
    /// returns `Ok(None)`.
    fn walk(
        &self,
        at: usize,
        held: &mut Held<'_>,
        mut spans: Option<&mut Vec<MemberSpan>>,
    ) -> Result<Option<usize>, Fault> {
        let mut step = Ok(Step::Starts(at));
        loop {
            step = match step? {
                Step::Starts(at) => match self.s.get(at) {
                    Some(b'[' | b'{') if held.open + 1 > self.levels => Err(Fault::Deep),
                    Some(b'[') => {
                        let first = self.skip(at + 1);
                        if self.s.get(first) == Some(&b']') {
                            Ok(Step::Ended(first + 1))
                        } else if held.opens().is_some() {
                            Ok(Step::Starts(first))
                        } else {
                            Ok(Step::Refused)
                        }
                    }
                    Some(b'{') => self.object(at, held),
                    _ => self.scalar(at, held.open).map(Step::Ended),
                },
                Step::Named(at) => self.name(at, held),
                Step::Ended(end) => match held.top() {
                    None => return Ok(Some(end)),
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
                Step::Refused => {
                    if let Some(spans) = spans {
                        spans.clear();
                        spans.shrink_to_fit();
                    }
                    yielded_to_stack();
                    return Ok(None);
                }
            };
        }
    }

    /// `object` scans the object that opens at `at` to its close, where it is empty, or to its
    /// first member's name, with the object open in `held`. Precondition: the object's level,
    /// `held.open + 1`, is within `self.levels`.
    fn object(&self, at: usize, held: &mut Held<'_>) -> Result<Step, Fault> {
        let first = self.skip(at + 1);
        if self.s.get(first) == Some(&b'}') {
            return Ok(Step::Ended(self.closed(first, held.open + 1, None)?));
        }
        let Some(place) = held.opens() else {
            return Ok(Step::Refused);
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

    /// `closing` gives `object` for a text whose outermost value ends at `behind` with spaces
    /// alone behind it, and the fault for any other byte there.
    fn closing(&self, behind: usize, object: bool) -> Result<bool, Fault> {
        let end = self.skip(behind);
        if end != self.s.len() {
            return Err(Fault::Decode("Extra data", end));
        }
        Ok(object)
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

/// `scan` gives whether `text` is an object, or the first fault. Its frame stands below every
/// call the scan makes, so it holds the choice between the two scans and no more: the check
/// behind the last value stands in [`Scan::closing`].
fn scan(text: &str, levels: usize, mut spans: Option<&mut Vec<MemberSpan>>) -> Result<bool, Fault> {
    let scan = Scan {
        s: text.as_bytes(),
        levels: levels.min(MAX_DEPTH),
    };
    let at = scan.skip(0);
    let object = scan.s.get(at) == Some(&b'{');
    let behind = match scan.s.get(at) {
        Some(b'[' | b'{') => match scan.nested(at, spans.as_deref_mut()) {
            Ok(Some(behind)) => Ok(behind),
            // The heap refused a place for an open container, and `nested` has returned: the
            // text starts again, each level of nesting a call.
            Ok(None) if object && spans.is_some() && scan.levels > 0 => {
                scan.members(at + 1, 1, spans)
            }
            Ok(None) => scan.term(at, 0),
            Err(fault) => Err(fault),
        },
        _ if text.starts_with('\u{feff}') => {
            let message = "Unexpected UTF-8 BOM (decode using utf-8-sig)";
            Err(Fault::Decode(message, 0))
        }
        _ => scan.scalar(at, 0),
    };
    match behind {
        Ok(behind) => scan.closing(behind, object),
        Err(fault) => Err(fault),
    }
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
