//! [`judge_order`] returns the reasons a profile's observed events fail observer order, the frontier each
//! observation names or one of the profile's conjunction chains. [`unmatched_acknowledgements`] returns
//! the reasons a dependent role's acknowledgements match no readiness its `after` role recorded, or
//! start behind the exit of an `after` role that declares a closing line. Each
//! returns its reasons in order, an empty list where the receipts hold, and reads its arguments alone.
//!
//! The functions read a decoded value by Python's rules. Reading a missing required member returns a
//! fault. A missing optional member reads as null, as an empty list where its items are read, or as the
//! empty text for an event's `detail`. An event's `after` is read by presence: a kept event without
//! `after` is checked against the order only where its `kind` is `observed`, and a checked event whose
//! `after` is absent or no object contradicts the order. `==` compares integers, floats and booleans by
//! value, and a member of a
//! container compares by [`same`]. Where Python raises on a value, the function returns a [`Text`] fault
//! that names the member read and, for a value of the wrong kind, the kind found there. The formatter
//! is the exception: it ends a chain with a reason or returns a fault.
//!
//! The formatter of a chain entry's detail reads the role's recorded inputs: a doubled brace writes one
//! brace, and a field `{NAME}` writes [`str_of`] of the input `NAME`. A field closes at its `}`: a `[`
//! in its name reads through the next `]`, a `!` takes one code point that `:` or `}` must follow, and a `:` reads
//! to the `}` that balances the braces behind it. A field reads as a lone brace where the detail ends
//! before it closes, where a `{` stands in its name outside an index, or where another code
//! point than `:` or `}` follows a conversion's code point. A closed field that holds `!`, `:`, `[` or
//! `.` is a fault, whatever its name. Any other closed field ends the chain with a reason where it is
//! empty, where its name is all decimal digits of Unicode 13.0 or opens with such digits whose value
//! passes `i64::MAX`, or where the inputs lack its name; a lone brace ends the chain with a reason too.
//! The formatter reads a detail from the left and stops at the first field or brace that ends the chain
//! or is a fault.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Bound;

use super::record::ordinal;
use super::shape::{self, Fault, Item, kind};
use crate::json::{Integer, Object, Value};
use crate::python::{self, equal, iterated, less, same, str_of, truthy};
use crate::text::{Text, text};

/// The value of an absent member.
static NULL: Value = Value::Null;

const OPEN: u32 = '{' as u32;
const CLOSE: u32 = '}' as u32;

fn shaped(at: &Text, fault: &Fault) -> Text {
    text!(at, ": ", fault.to_string())
}

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&NULL)
}

fn is_str(value: &Value, text: &str) -> bool {
    matches!(value, Value::String(held) if held == &text)
}

fn is_text(value: &Value, text: &Text) -> bool {
    matches!(value, Value::String(held) if held == text)
}

/// The ordinal an event's `ordinal` member names: an integer, or a boolean as 0 or 1.
fn counted(value: &Value) -> Option<Integer> {
    match value {
        Value::Integer(integer) => Some(integer.clone()),
        Value::Bool(flag) => Some(Integer::from(u64::from(*flag))),
        _ => None,
    }
}

/// The items of `object.get(key, [])`: none for an absent member, and a fault at `at` where
/// `shape::items` refuses the value.
fn items_of<'a>(
    object: &'a Object,
    key: &str,
    at: &Text,
) -> Result<impl Iterator<Item = Item<'a>> + use<'a>, Text> {
    let items = object.get(key).map(shape::items).transpose();
    Ok(items
        .map_err(|fault| shaped(at, &fault))?
        .into_iter()
        .flatten())
}

/// `cases_of` reads the `cases` of the section of `role` one item at a time: each item is the case, or the
/// fault of an item that is no object, which a caller reads when it reaches that item.
fn cases_of<'a>(
    section: &'a Object,
    role: &Value,
) -> Result<impl Iterator<Item = Result<&'a Object, Text>>, Text> {
    let at = text!("the section of role ", str_of(role));
    let items = items_of(section, "cases", &text!(at, "'s `cases`"))?;
    Ok(items.map(move |item| {
        item.object()
            .map_err(|fault| shaped(&text!("a case of ", at), &fault))
    }))
}

/// An event kept under its ordinal: the first of the events of that ordinal.
struct Kept<'a> {
    ordinal: Integer,
    written: &'a Value,
    event: &'a Value,
    members: &'a Object,
}

impl<'a> Kept<'a> {
    /// `event[key]`, a fault where the event holds no `key`.
    fn held(&self, key: &str) -> Result<&'a Value, Text> {
        self.members.get(key).ok_or_else(|| {
            text!(
                "observed event ",
                str_of(self.written),
                " holds no `",
                key,
                "`"
            )
        })
    }
}

/// The kept events in the order of their first ordinal, and their places by ordinal.
#[derive(Default)]
struct Events<'a> {
    kept: Vec<Kept<'a>>,
    by_ordinal: BTreeMap<Integer, usize>,
}

impl<'a> Events<'a> {
    /// `events.setdefault(ordinal, event)`: the event kept under `event`'s ordinal.
    fn keep(&mut self, event: Kept<'a>) -> &Kept<'a> {
        let kept = &mut self.kept;
        let at = *self
            .by_ordinal
            .entry(event.ordinal.clone())
            .or_insert_with(|| {
                kept.push(event);
                kept.len() - 1
            });
        &self.kept[at]
    }

    fn get(&self, ordinal: &Integer) -> Option<&Kept<'a>> {
        self.by_ordinal.get(ordinal).map(|&at| &self.kept[at])
    }

    /// The kept events whose ordinal exceeds `position`, in ascending ordinal.
    fn past(&self, position: &Integer) -> impl Iterator<Item = &Kept<'a>> {
        self.by_ordinal
            .range((Bound::Excluded(position), Bound::Unbounded))
            .map(|(_, &at)| &self.kept[at])
    }
}

/// The inputs each role recorded, by the role's value in first-seen order; a later case's value of a name
/// replaces an earlier one in the name's first place.
type Inputs<'a> = Vec<(&'a Value, Object)>;

/// `inputs.setdefault(role, {})`: the inputs recorded under `role`, an empty object on its first use. An
/// array or an object as `role` is a fault.
fn recorded<'a, 'b>(inputs: &'b mut Inputs<'a>, role: &'a Value) -> Result<&'b mut Object, Text> {
    if matches!(role, Value::Array(_) | Value::Object(_)) {
        return Err(shaped(
            &text!("the `role` of a section"),
            &Fault::Hashed(kind(role)),
        ));
    }
    let at = match inputs.iter().position(|(key, _)| same(key, role)) {
        Some(at) => at,
        None => {
            inputs.push((role, Object::new()));
            inputs.len() - 1
        }
    };
    Ok(&mut inputs[at].1)
}

/// `recorded.update(inputs or {})`. A truthy `inputs` of any kind but an object is a fault.
fn merge(recorded: &mut Object, inputs: Option<&Value>, role: &Value) -> Result<(), Text> {
    let Some(inputs) = inputs.filter(|inputs| truthy(inputs)) else {
        return Ok(());
    };
    let inputs = shape::object(inputs).map_err(|fault| {
        shaped(
            &text!("the `inputs` of a case of role ", str_of(role)),
            &fault,
        )
    })?;
    for (name, value) in inputs.iter() {
        recorded.insert(name.clone(), value.clone());
    }
    Ok(())
}

/// A case's events: its `observed` items, then its `killed` and its `ready` where each is truthy. A
/// string's code point and an object's key stand as `None`, the place of an item that holds no members.
fn events_of<'a>(case: &'a Object, role: &Value) -> Result<Vec<Option<&'a Value>>, Text> {
    let at = text!("the `observed` of a case of role ", str_of(role));
    let observed = items_of(case, "observed", &at)?;
    let mut events: Vec<Option<&Value>> = observed
        .map(|item| match item {
            Item::Entry(event) => Some(event),
            Item::Key(_) | Item::CodePoint(_) => None,
        })
        .collect();
    for key in ["killed", "ready"] {
        if let Some(event) = case.get(key).filter(|event| truthy(event)) {
            events.push(Some(event));
        }
    }
    Ok(events)
}

/// Judges one event of `section` against the events kept so far, and keeps it under its ordinal where no
/// event is kept there yet.
fn observe<'a>(
    reasons: &mut Vec<Text>,
    events: &mut Events<'a>,
    section: &'a Object,
    event: Option<&'a Value>,
) {
    let role = member(section, "role");
    let read = match event {
        Some(event @ Value::Object(members)) => {
            counted(member(members, "ordinal")).map(|at| (event, members, at))
        }
        _ => None,
    };
    let Some((event, members, at)) = read else {
        reasons.push(text!(
            "role ",
            str_of(role),
            " orders an event by wall time only"
        ));
        return;
    };
    let routed = ["role", "profile", "episode"]
        .iter()
        .all(|key| same(member(members, key), member(section, key)));
    if !routed {
        reasons.push(text!("role ", str_of(role), " carries a misrouted event"));
        return;
    }
    let written = member(members, "ordinal");
    let kept = events.keep(Kept {
        ordinal: at,
        written,
        event,
        members,
    });
    if !equal(kept.event, event) {
        reasons.push(text!("two events claim observer ordinal ", str_of(written)));
    }
}

/// `contradicts` holds where a member of `after` holds a value other than an ordinal, an ordinal at or
/// above `kept`'s, or the ordinal of a kept event of another role. Once every member of `after` passes,
/// it holds where an event of `earlier` stands above the ordinal `after` gives its role, zero for a role
/// `after` omits.
fn contradicts(
    events: &Events<'_>,
    kept: &Kept<'_>,
    after: &Object,
    earlier: &[&Kept<'_>],
) -> Result<bool, Text> {
    let mut bounds = Vec::new();
    for (role, value) in after.iter() {
        let Some(at) = counted(value) else {
            return Ok(true);
        };
        if at >= kept.ordinal {
            return Ok(true);
        }
        if let Some(holder) = events.get(&at)
            && !is_text(holder.held("role")?, role)
        {
            return Ok(true);
        }
        bounds.push((role, at));
    }
    let zero = Integer::from(0_u64);
    for other in earlier {
        let role = other.held("role")?;
        let bound = bounds.iter().find(|(key, _)| is_text(role, key));
        if *bound.map_or(&zero, |(_, at)| at) < other.ordinal {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `frontiers` returns a reason for each kept event whose frontier contradicts its observer order, in the
/// order its ordinal first appeared. It checks an event that holds `after` or whose `kind` is `observed`.
/// A checked event yields a reason when `after` is missing or has a non-object value.
fn frontiers(events: &Events<'_>) -> Result<Vec<Text>, Text> {
    let mut reasons = Vec::new();
    for kept in &events.kept {
        let named = kept.members.get("after");
        if named.is_none() && !is_str(kept.held("kind")?, "observed") {
            continue;
        }
        let mut earlier = Vec::new();
        for other in &events.kept {
            if other.ordinal < kept.ordinal && !equal(other.held("role")?, kept.held("role")?) {
                earlier.push(other);
            }
        }
        let contradicted = match named {
            Some(Value::Object(after)) => contradicts(events, kept, after, &earlier)?,
            _ => true,
        };
        if contradicted {
            reasons.push(text!(
                "event ",
                str_of(kept.written),
                " names a frontier its observer order contradicts"
            ));
        }
    }
    Ok(reasons)
}

/// `cut` returns the prefix of `text` before its first `separator` and the suffix after it. The suffix is
/// empty when `text` contains no `separator`.
fn cut(text: &Text, separator: char) -> (Text, Text) {
    let mut codes = text.code_points();
    let head = Text::from_code_points(
        codes
            .by_ref()
            .take_while(|&code| code != u32::from(separator)),
    );
    let rest = Text::from_code_points(codes);
    (
        head.expect("the code points of a text"),
        rest.expect("the code points of a text"),
    )
}

/// `Detail` holds the formatted detail; `Unrecorded` holds the words for the field or brace that ends the
/// chain.
enum Formatted {
    Detail(Text),
    Unrecorded(Text),
}

fn decimal(code: u32) -> bool {
    char::from_u32(code).and_then(python::digit_value).is_some() && !python::is_later_digit(code)
}

fn field_fault(entry: &Text, part: u32) -> Text {
    let words = match char::from_u32(part) {
        Some('!') => "a field with a conversion",
        Some(':') => "a field with a format specification",
        Some('[') => "a field with an index",
        _ => "a field with an attribute",
    };
    text!("the conjunction entry ", entry, " formats ", words)
}

/// `field` reads a field to its closing brace and returns its name, or `None` where the detail ends first,
/// where `{` stands in the name, or where the code point after a conversion's letter is neither `:` nor
/// `}`. A `[` reads through its `]`, and a format specification closes at the `}` that balances its
/// braces. For a closed field containing `!`, `:`, `[` or `.`, `field` returns the fault of the first of
/// them.
fn field(entry: &Text, codes: &mut impl Iterator<Item = u32>) -> Result<Option<Text>, Text> {
    let mut name = Text::new();
    let mut refused = None;
    let mut end = loop {
        let Some(code) = codes.next() else {
            return Ok(None);
        };
        match char::from_u32(code) {
            Some('{') => return Ok(None),
            Some('}' | ':' | '!') => break code,
            Some('[') => {
                refused.get_or_insert(code);
                if !codes.any(|code| code == u32::from(']')) {
                    return Ok(None);
                }
            }
            Some('.') => {
                refused.get_or_insert(code);
            }
            _ => name.push_code_point(code).expect("a code point of a text"),
        }
    };
    if end == u32::from('!') {
        refused.get_or_insert(end);
        let _letter = codes.next();
        end = match codes.next() {
            Some(code) if code == CLOSE || code == u32::from(':') => code,
            _ => return Ok(None),
        };
    }
    if end == u32::from(':') {
        refused.get_or_insert(end);
        let mut depth = 1_usize;
        while depth > 0 {
            match codes.next() {
                None => return Ok(None),
                Some(OPEN) => depth += 1,
                Some(CLOSE) => depth -= 1,
                Some(_) => {}
            }
        }
    }
    match refused {
        Some(part) => Err(field_fault(entry, part)),
        None => Ok(Some(name)),
    }
}

/// `overflows` reports whether the decimal digits that open `name` pass `i64::MAX` in value ahead of the
/// first code point of `name` that is no decimal digit.
fn overflows(name: &Text) -> bool {
    let mut value = 0_i64;
    for code in name.code_points() {
        let digit = char::from_u32(code).filter(|_| decimal(code));
        let Some(digit) = digit.and_then(python::digit_value) else {
            return false;
        };
        let next = value
            .checked_mul(10)
            .and_then(|tens| tens.checked_add(i64::from(digit)));
        match next {
            Some(next) => value = next,
            None => return true,
        }
    }
    false
}

/// `formatted` scans `detail` from left to right and returns `Unrecorded` at the first field or brace that
/// ends the chain, or the fault of the first field that `field` refuses.
fn formatted(entry: &Text, detail: &Text, inputs: Option<&Object>) -> Result<Formatted, Text> {
    let unrecorded = |words: &str| Ok(Formatted::Unrecorded(Text::from(words)));
    let mut out = Text::new();
    let mut codes = detail.code_points().peekable();
    while let Some(code) = codes.next() {
        if matches!(code, OPEN | CLOSE) && codes.next_if_eq(&code).is_some() {
            out.push_code_point(code).expect("a brace is a code point");
            continue;
        }
        match code {
            CLOSE => return unrecorded("a lone brace"),
            OPEN => {
                let Some(name) = field(entry, &mut codes)? else {
                    return unrecorded("a lone brace");
                };
                if name.is_empty() {
                    return unrecorded("an empty field");
                }
                if name.code_points().all(decimal) || overflows(&name) {
                    return unrecorded("a numbered field");
                }
                match inputs.and_then(|inputs| inputs.get_text(&name)) {
                    Some(value) => out.push_text(&str_of(value)),
                    None => return unrecorded(&name.repr()),
                }
            }
            _ => out.push_code_point(code).expect("a code point of a text"),
        }
    }
    Ok(Formatted::Detail(out))
}

fn holds(value: &Value, detail: &Text) -> Result<bool, Fault> {
    match value {
        Value::String(text) => Ok(text.contains(detail)),
        Value::Array(items) => Ok(items.iter().any(|item| is_text(item, detail))),
        Value::Object(object) => Ok(object.get_text(detail).is_some()),
        _ => Err(Fault::Iterated(kind(value))),
    }
}

/// `found` returns the ordinal of the first kept event past `position` that matches `role`, `name` and
/// `detail`. It matches `name` against the event's truthy `name` or, where that member is missing or
/// falsy, its `kind`. A missing `detail` matches the empty text alone.
fn found(
    events: &Events<'_>,
    position: &Integer,
    role: &Text,
    name: &Text,
    detail: &Text,
) -> Result<Option<Integer>, Text> {
    for kept in events.past(position) {
        if !is_text(kept.held("role")?, role) {
            continue;
        }
        let named = match kept.members.get("name") {
            Some(named) if truthy(named) => named,
            _ => kept.held("kind")?,
        };
        if !is_text(named, name) {
            continue;
        }
        let held = match kept.members.get("detail") {
            None => detail.is_empty(),
            Some(value) => holds(value, detail).map_err(|fault| {
                shaped(
                    &text!("the `detail` of observed event ", str_of(kept.written)),
                    &fault,
                )
            })?,
        };
        if held {
            return Ok(Some(kept.ordinal.clone()));
        }
    }
    Ok(None)
}

fn iterated_at<'v>(value: &'v Value, at: &str) -> Result<Cow<'v, [Value]>, Text> {
    iterated(value).ok_or_else(|| shaped(&Text::from(at), &Fault::Iterated(kind(value))))
}

/// `chains` returns at most one reason per conjunction chain. For each entry of the form `ROLE:NAME
/// DETAIL`, `found` selects the first kept event past the chain's position that matches the role, the
/// name and the formatted detail.
fn chains(profile: &Object, events: &Events<'_>, inputs: &Inputs<'_>) -> Result<Vec<Text>, Text> {
    let mut reasons = Vec::new();
    let Some(conjunction) = profile.get("conjunction") else {
        return Ok(reasons);
    };
    for chain in iterated_at(conjunction, "the profile's `conjunction`")?.iter() {
        let mut position = Integer::from(0_u64);
        for entry in iterated_at(chain, "a chain of the profile's `conjunction`")?.iter() {
            let entry = shape::string(entry).map_err(|fault| {
                shaped(
                    &text!("an entry of a chain of the profile's `conjunction`"),
                    &fault,
                )
            })?;
            let (role, wanted) = cut(entry, ':');
            let (name, detail) = cut(&wanted, ' ');
            let recorded = inputs
                .iter()
                .find(|(key, _)| is_text(key, &role))
                .map(|(_, recorded)| recorded);
            let detail = match formatted(entry, &detail, recorded)? {
                Formatted::Detail(detail) => detail,
                Formatted::Unrecorded(words) => {
                    reasons.push(text!(
                        "the conjunction entry ",
                        entry,
                        " names input ",
                        words,
                        " role ",
                        role,
                        " did not record"
                    ));
                    break;
                }
            };
            let Some(at) = found(events, &position, &role, &name, &detail)? else {
                reasons.push(text!(
                    "the episode lacks ",
                    entry,
                    " after the conjunction's earlier entries"
                ));
                break;
            };
            position = at;
        }
    }
    Ok(reasons)
}

/// `judge_order` returns the reasons the observed events of `sections` fail observer order, the frontier
/// each observation names or a conjunction chain of `profile`, in that order. It reads `sections` in the
/// order given.
///
/// A case's events are its `observed` items, then its `killed` and its `ready` where each is truthy. The
/// first reasons name each event that is no object or whose `ordinal` is neither an integer nor a boolean,
/// each event one of whose `role`, `profile` and `episode` differs from its section's, and each event
/// unequal to the event kept under its ordinal, where a boolean stands under 0 or 1, in the order of the
/// sections, cases and events. Then comes one reason for each kept
/// event whose frontier contradicts the order, in the order its ordinal first appeared, and at most one
/// reason for each chain.
///
/// # Errors
///
/// `judge_order` returns `Err(Text)` for the first of these that it reads:
///
/// - While it reads the sections: `cases` or `observed` of a kind with no items, a case that is no
///   object, an array or object `role` in a section with at least one case, and truthy `inputs` that
///   are no object.
/// - While it checks the frontiers: a kept event that holds neither `after` nor `kind`; and, for a
///   checked event with a kept event below its ordinal, that lower event without `role` or the checked
///   event without `role`.
/// - While it reads the chains, each up to its first entry that fails: a `conjunction` or a chain of a
///   kind with no items; an entry that is no string; and a closed field of the entry's detail
///   containing `!`, `:`, `[` or `.`, where no field or brace to its left ends the chain.
/// - While it seeks an entry among the kept events past the chain's position, up to the first that
///   matches: an absent `role`; where the role matches, an absent `kind` beside a `name` that is
///   absent or falsy; and where the name matches too, a `detail` that is null, a number or a boolean.
pub fn judge_order(profile: &Object, sections: &[&Object]) -> Result<Vec<Text>, Text> {
    let mut reasons = Vec::new();
    let mut events = Events::default();
    let mut inputs: Inputs<'_> = Vec::new();
    for section in sections {
        let role = member(section, "role");
        for case in cases_of(section, role)? {
            let recorded = recorded(&mut inputs, role)?;
            let case = case?;
            merge(recorded, case.get("inputs"), role)?;
            for event in events_of(case, role)? {
                observe(&mut reasons, &mut events, section, event);
            }
        }
    }
    reasons.extend(frontiers(&events)?);
    reasons.extend(chains(profile, &events, &inputs)?);
    Ok(reasons)
}

fn sole<'a>(
    by_role: &[(&Value, Vec<&'a Object>)],
    held: impl Fn(&Value) -> bool,
) -> Option<&'a Object> {
    match by_role.iter().find(|(key, _)| held(key)) {
        Some((_, sections)) if sections.len() == 1 => Some(sections[0]),
        _ => None,
    }
}

/// A readiness of an `after` role's case: its `ready` ordinal, and beside it what the case
/// records under `end`. The outer option is empty where the case records nothing there, a null
/// included. The inner one holds the ordinal of the case's exit event, an event of the kind `exit`
/// that matches as the case's `start` and `ready` do and holds an integer ordinal, and is empty
/// for every other value.
type Ready<'a> = (&'a Value, Option<Option<&'a Value>>);

/// `readiness` returns the [`Ready`] of `entry` when its `ready` ordinal strictly exceeds the
/// `start` ordinal and both events match their kinds, `profile_name`, `after`, `episode` and
/// `entry`'s `id`.
fn readiness<'a>(
    entry: &'a Object,
    profile_name: &Text,
    after: &Value,
    episode: &Value,
) -> Option<Ready<'a>> {
    let (Value::Object(ready), Value::Object(start)) =
        (member(entry, "ready"), member(entry, "start"))
    else {
        return None;
    };
    let named = |event: &Object, kind: &str| {
        is_str(member(event, "kind"), kind)
            && is_text(member(event, "profile"), profile_name)
            && equal(member(event, "role"), after)
            && equal(member(event, "episode"), episode)
            && equal(member(event, "case"), member(entry, "id"))
    };
    let (begun, at) = (member(start, "ordinal"), member(ready, "ordinal"));
    let exit = match member(entry, "end") {
        Value::Null => None,
        Value::Object(end) if named(end, "exit") => {
            Some(Some(member(end, "ordinal")).filter(|at| ordinal(at)))
        }
        _ => Some(None),
    };
    (named(ready, "ready")
        && named(start, "start")
        && ordinal(begun)
        && ordinal(at)
        && less(begun, at) == Some(true))
    .then_some((at, exit))
}

/// `served` returns whether the `start` of `entry`, a case that [`acknowledged`] holds, stands
/// ahead of the exit of a case of `ready` whose readiness its `ack` acknowledges: that case
/// records nothing under `end`, or the `start` ordinal stands strictly below the ordinal of its
/// exit event.
fn served(entry: &Object, ready: &[Ready<'_>]) -> bool {
    let (Value::Object(ack), Value::Object(start)) = (member(entry, "ack"), member(entry, "start"))
    else {
        return false;
    };
    let (acknowledges, begun) = (member(ack, "acknowledges"), member(start, "ordinal"));
    let ahead = |exit: Option<&Value>| exit.is_some_and(|exit| less(begun, exit) == Some(true));
    ready
        .iter()
        .any(|(held, exit)| same(held, acknowledges) && exit.is_none_or(ahead))
}

/// `acknowledged` returns `Ok(true)` when `ack.acknowledges` matches a `ready` ordinal strictly below
/// `ack.ordinal`, `ack.ordinal` is strictly below `start.ordinal`, and both events of `entry` match their
/// kinds, `profile_name`, `role`, `entry`'s `id` and `episode`. When both events match those kinds and
/// names, it returns `Err(Text)` if `ack.acknowledges` is an array or an object.
fn acknowledged(
    entry: &Object,
    profile_name: &Text,
    role: &Text,
    episode: &Value,
    ready: &[Ready<'_>],
) -> Result<bool, Text> {
    let (Value::Object(ack), Value::Object(start)) = (member(entry, "ack"), member(entry, "start"))
    else {
        return Ok(false);
    };
    let both = |key: &str, held: &dyn Fn(&Value) -> bool| {
        equal(member(ack, key), member(start, key)) && held(member(start, key))
    };
    let named = is_str(member(ack, "kind"), "ack")
        && is_str(member(start, "kind"), "start")
        && both("profile", &|value| is_text(value, profile_name))
        && both("role", &|value| is_text(value, role))
        && both("case", &|value| equal(value, member(entry, "id")))
        && both("episode", &|value| equal(value, episode));
    let acknowledges = member(ack, "acknowledges");
    if named && matches!(acknowledges, Value::Array(_) | Value::Object(_)) {
        return Err(shaped(
            &text!("the `acknowledges` of an `ack` of role ", role),
            &Fault::Hashed(kind(acknowledges)),
        ));
    }
    let (acked, begun) = (member(ack, "ordinal"), member(start, "ordinal"));
    Ok(named
        && ready.iter().any(|(held, _)| same(held, acknowledges))
        && ordinal(acked)
        && ordinal(begun)
        && ordinal(acknowledges)
        && less(acknowledges, acked) == Some(true)
        && less(acked, begun) == Some(true))
}

/// `unmatched_acknowledgements` returns one reason for each role of `profile`'s `roles`, in their order,
/// whose `after` is non-null, for which `by_role` holds exactly one section each for the role and its
/// predecessor, and one of whose cases acknowledges no readiness the predecessor recorded before the
/// case's start or, where the predecessor declares a closing line, does not start ahead of the
/// predecessor's exit. The role's first such case gives the one reason. `by_role` holds each role's
/// value with its sections, in first-seen order, under keys that
/// differ by [`same`]; the first pair whose key matches a role decides its sections.
///
/// A case acknowledges a readiness where its `ack` and `start` and the predecessor case's `start` and
/// `ready` each hold their kind, the profile's name, their role, their case's `id` (an absent `case`
/// equals an absent `id`) and the dependent
/// section's `episode`, every ordinal is an integer and no boolean, `acknowledges` is the `ready` ordinal,
/// and the ordinals rise strictly from the predecessor's `start` through `ready` and `ack` to the case's
/// `start`.
///
/// A predecessor declares a closing line where `after` is a text that names a declared role whose
/// `closing` is truthy: such a role serves until it is closed. A case that acknowledges a readiness
/// of such a role starts ahead of its exit where the predecessor's case of that readiness records,
/// under `end`, an event of the kind `exit` that is named as its `start` and `ready` are and holds an
/// integer ordinal, and the case's `start` ordinal stands strictly below it. A predecessor's case
/// that records another value there lets no case start ahead of its exit. One that records nothing
/// there, a null included, is not held here: this function reads the receipts' own events, and the
/// command `judge` refuses a recorded case with no exit event beside its run's files. No pair whose
/// predecessor declares no closing line is held to an exit: a role that is ready and then exits of
/// itself is followed behind its exit.
///
/// # Errors
///
/// `unmatched_acknowledgements` returns `Err(Text)` for any of the following: `roles` that is absent or
/// has a non-object value, a non-object role declaration, an array or object `after` on a role with
/// exactly one section in `by_role`, `cases` of a kind with no items in either section of a matched pair,
/// a non-object case in the predecessor's section or in the role's section up to its first unmatched case,
/// or an array or object `acknowledges` in a checked case whose `ack` and `start` match their expected
/// kinds, profile, role, case id and episode.
pub fn unmatched_acknowledgements(
    profile_name: &Text,
    profile: &Object,
    by_role: &[(&Value, Vec<&Object>)],
) -> Result<Vec<Text>, Text> {
    let roles = profile
        .get("roles")
        .ok_or_else(|| text!("the profile holds no `roles`"))?;
    let roles =
        shape::object(roles).map_err(|fault| shaped(&text!("the profile's `roles`"), &fault))?;
    let mut reasons = Vec::new();
    for (role, declared) in roles.iter() {
        let declared =
            shape::object(declared).map_err(|fault| shaped(&text!("role ", role), &fault))?;
        let after = member(declared, "after");
        if matches!(after, Value::Null) {
            continue;
        }
        let Some(section) = sole(by_role, |key| is_text(key, role)) else {
            continue;
        };
        if matches!(after, Value::Array(_) | Value::Object(_)) {
            return Err(shaped(
                &text!("the `after` of role ", role),
                &Fault::Hashed(kind(after)),
            ));
        }
        let Some(predecessor) = sole(by_role, |key| same(key, after)) else {
            continue;
        };
        let closes = matches!(after, Value::String(name) if matches!(roles.get_text(name),
            Some(Value::Object(followed)) if truthy(member(followed, "closing"))));
        let episode = member(section, "episode");
        let mut ready = Vec::new();
        for entry in cases_of(predecessor, after)? {
            ready.extend(readiness(entry?, profile_name, after, episode));
        }
        for entry in cases_of(section, &Value::String(role.clone()))? {
            let entry = entry?;
            let reason = if !acknowledged(entry, profile_name, role, episode, &ready)? {
                text!(
                    " acknowledges no readiness the ",
                    str_of(after),
                    " role recorded before its start"
                )
            } else if closes && !served(entry, &ready) {
                text!(
                    " does not start ahead of the exit event of the ",
                    str_of(after),
                    " role's case whose readiness it acknowledges"
                )
            } else {
                continue;
            };
            reasons.push(text!("role ", role, reason));
            break;
        }
    }
    Ok(reasons)
}

#[cfg(test)]
#[path = "order_tests.rs"]
mod tests;
