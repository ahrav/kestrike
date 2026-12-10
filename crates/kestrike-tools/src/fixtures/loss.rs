//! The fixture writer checks whether the Rust replay covers a trace of `quint/loss.qnt`. In the
//! production code a create and a flip each write an attach record, and a retirement makes a
//! settling write to the shard record. [`left_out`] returns the sentence that names the first step at
//! which such a write changes what a later step of the model reads.
//!
//! [`left_out`] requires `plain` to decode every state successfully before the walk begins. Inside
//! the walk, a sentence found at a step returns ahead of a fault in a member that only a later step
//! reads, and a fault in a member a step reads returns ahead of a later step's sentence.
//!
//! Values compare, look up and hash as Python's do: `1`, `true` and `1.0` are one value and one key,
//! map equality ignores the order of entries, sequence equality keeps the order of members, and a map
//! used as a key is a type fault.

use std::fmt;
use std::rc::Rc;

use crate::json::{Integer, MAX_DEPTH, Object, Value};
use crate::python;
use crate::text::{Text, text};

/// The member of an ITF state that holds the loss model's state.
pub const STATE: &str = "lossCase::loss::st";
const PROVISIONED: u64 = 1;
const RETIRED: u64 = 3;
const RETIREMENTS: [&str; 2] = ["abandon", "retire"];
/// Each row is the `act`, `op`, `pc` and `res` of an event that makes the settling write.
const SETTLING: [[&str; 4]; 3] = [
    ["write", "abandon", "retire", "ok"],
    ["write", "retire", "retire", "retire"],
    ["read", "retire", "settle", "settled"],
];

/// A decoded ITF value.
#[derive(Clone, Debug)]
enum Plain {
    /// A JSON text, number, boolean or `null`.
    Atom(Value),
    Seq(Rc<[Plain]>),
    Map(Rc<[(Plain, Plain)]>),
}

/// Each [`Refusal`] category identifies a Python exception class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    KeyError,
    TypeError,
    ValueError,
    IndexError,
    AttributeError,
    RecursionError,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Self::KeyError => "KeyError",
            Self::TypeError => "TypeError",
            Self::ValueError => "ValueError",
            Self::IndexError => "IndexError",
            Self::AttributeError => "AttributeError",
            Self::RecursionError => "RecursionError",
        }
    }
}

/// `Refusal` records the [`Class`] and message of a fault that ends decoding or a walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    class: Class,
    words: String,
}

impl Refusal {
    pub fn class(&self) -> Class {
        self.class
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

impl std::error::Error for Refusal {}

macro_rules! refuse {
    ($class:ident, $($words:tt)+) => {
        Err(Refusal { class: Class::$class, words: format!($($words)+) })
    };
}

/// `plain` interprets single-member `#bigint` and `#map` objects as ITF integers and maps.
fn plain(value: &Value) -> Result<Plain, Refusal> {
    decode(value, 0)
}

/// Single-member ITF objects tagged `#bigint` and `#map` decode as integers and maps, respectively.
fn decode(value: &Value, depth: usize) -> Result<Plain, Refusal> {
    level(value, depth)?;
    match value {
        Value::Object(object) => object_of(object, depth),
        Value::Array(items) => sequence(items.iter().map(Member::Item), depth),
        _ => Ok(Plain::Atom(value.clone())),
    }
}

fn level(value: &Value, depth: usize) -> Result<(), Refusal> {
    match value {
        Value::Object(_) | Value::Array(_) if depth >= MAX_DEPTH => {
            refuse!(
                RecursionError,
                "a value nested deeper than {MAX_DEPTH} levels"
            )
        }
        _ => Ok(()),
    }
}

fn object_of(object: &Object, depth: usize) -> Result<Plain, Refusal> {
    let mut members = object.iter();
    if let (Some((key, held)), None) = (members.next(), members.next()) {
        if *key == "#bigint" {
            level(held, depth + 1)?;
            return integer(held);
        }
        if *key == "#map" {
            return map_of(held, depth + 1);
        }
        if *key == "#set" || *key == "#tup" {
            return sequence(members_of(held, depth + 1)?, depth + 1);
        }
    }
    let mut map = Vec::with_capacity(object.len());
    for (key, held) in object.iter() {
        let member = decode(held, depth + 1)?;
        map.push((Plain::Atom(Value::String(key.clone())), member));
    }
    Ok(Plain::Map(map.into()))
}

fn integer(held: &Value) -> Result<Plain, Refusal> {
    match (held, python::int(held)) {
        (Value::Array(_) | Value::Object(_) | Value::Null, _) => {
            refuse!(TypeError, "int() of a {}", python::type_name(held))
        }
        (_, Ok(integer)) => Ok(Plain::Atom(Value::Integer(integer))),
        (_, Err(words)) => refuse!(ValueError, "{words}"),
    }
}

fn map_of(held: &Value, depth: usize) -> Result<Plain, Refusal> {
    let mut map = Vec::new();
    for pair in members_of(held, depth)? {
        let mut members: Box<dyn Iterator<Item = Member<'_>>> = match pair {
            Member::Item(value) => members_of(value, depth + 1)?,
            Member::Key(text) => Box::new(text.code_points().map(Member::Code)),
            Member::Code(code) => Box::new(std::iter::once(Member::Code(code))),
        };
        let (Some(key), Some(member), None) = (members.next(), members.next(), members.next())
        else {
            return refuse!(ValueError, "a pair of a map holds other than two members");
        };
        let key = key.decode(depth + 2)?;
        let member = member.decode(depth + 2)?;
        insert(&mut map, key, member)?;
    }
    Ok(Plain::Map(map.into()))
}

fn sequence<'a>(items: impl Iterator<Item = Member<'a>>, depth: usize) -> Result<Plain, Refusal> {
    let mut decoded = Vec::new();
    for item in items {
        decoded.push(item.decode(depth + 1)?);
    }
    Ok(Plain::Seq(decoded.into()))
}

enum Member<'a> {
    Item(&'a Value),
    Key(&'a Text),
    Code(u32),
}

impl Member<'_> {
    fn decode(&self, depth: usize) -> Result<Plain, Refusal> {
        match self {
            Self::Item(value) => decode(value, depth),
            Self::Key(text) => Ok(Plain::Atom(Value::String((*text).clone()))),
            Self::Code(code) => {
                let text = Text::from_code_points([*code]).expect("a code point of a text");
                Ok(Plain::Atom(Value::String(text)))
            }
        }
    }
}

fn members_of(
    value: &Value,
    depth: usize,
) -> Result<Box<dyn Iterator<Item = Member<'_>> + '_>, Refusal> {
    level(value, depth)?;
    Ok(match value {
        Value::Array(items) => Box::new(items.iter().map(Member::Item)),
        Value::Object(object) => Box::new(object.iter().map(|(key, _)| Member::Key(key))),
        Value::String(text) => Box::new(text.code_points().map(Member::Code)),
        _ => return refuse!(TypeError, "a {} holds no members", python::type_name(value)),
    })
}

fn find<T>(entries: &[(Plain, T)], key: &Plain) -> Result<Option<usize>, Refusal> {
    if !key.hashable() {
        return refuse!(TypeError, "a {} is unhashable", key.kind());
    }
    Ok(entries.iter().position(|(held, _)| held.same(key)))
}

fn insert<T>(entries: &mut Vec<(Plain, T)>, key: Plain, value: T) -> Result<(), Refusal> {
    match find(entries, &key)? {
        Some(slot) => entries[slot].1 = value,
        None => entries.push((key, value)),
    }
    Ok(())
}

impl Plain {
    fn kind(&self) -> &'static str {
        match self {
            Self::Atom(value) => python::type_name(value),
            Self::Seq(_) => "tuple",
            Self::Map(_) => "dict",
        }
    }

    fn hashable(&self) -> bool {
        match self {
            Self::Atom(_) => true,
            Self::Seq(items) => items.iter().all(Self::hashable),
            Self::Map(_) => false,
        }
    }

    fn equal(&self, other: &Self) -> bool {
        self.alike(other, false)
    }

    fn same(&self, other: &Self) -> bool {
        self.alike(other, true)
    }

    fn alike(&self, other: &Self, member: bool) -> bool {
        match (self, other) {
            (Self::Atom(left), Self::Atom(right)) if member => python::same(left, right),
            (Self::Atom(left), Self::Atom(right)) => python::equal(left, right),
            (Self::Seq(left), Self::Seq(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right.iter())
                        .all(|(one, two)| one.same(two))
            }
            (Self::Map(left), Self::Map(right)) => {
                left.len() == right.len()
                    && left.iter().all(|(key, held)| match find(right, key) {
                        Ok(Some(slot)) => held.same(&right[slot].1),
                        _ => false,
                    })
            }
            _ => false,
        }
    }

    fn at(&self, key: &Self) -> Result<Self, Refusal> {
        match self {
            Self::Map(entries) => match find(entries, key)? {
                Some(slot) => Ok(entries[slot].1.clone()),
                None => refuse!(KeyError, "no key {}", key.repr()),
            },
            Self::Seq(items) => Ok(items[index(key, items.len(), self)?].clone()),
            Self::Atom(Value::String(text)) => {
                let code = text.code_points().nth(index(key, text.len(), self)?);
                let code = code.and_then(|code| Text::from_code_points([code]));
                Ok(Self::Atom(Value::String(
                    code.expect("a code point of the text"),
                )))
            }
            Self::Atom(_) => refuse!(TypeError, "a {} takes no key", self.kind()),
        }
    }

    fn get(&self, key: &str) -> Result<Self, Refusal> {
        self.at(&Self::Atom(Value::String(Text::from(key))))
    }

    fn is(&self, texts: &[&str]) -> bool {
        matches!(self, Self::Atom(Value::String(held)) if texts.iter().any(|text| *held == *text))
    }

    fn equals(&self, number: u64) -> bool {
        self.equal(&Self::Atom(Value::Integer(Integer::from(number))))
    }

    fn plus(&self, count: u64) -> Result<Version, Refusal> {
        let whole = Integer::from(count);
        let sum = match self {
            Self::Atom(Value::Integer(integer)) => Integer::sum([integer, &whole]),
            Self::Atom(Value::Bool(flag)) => {
                Integer::sum([&Integer::from(u64::from(*flag)), &whole])
            }
            Self::Atom(Value::Float(float)) => {
                return Ok(Version::Sum(Self::Atom(Value::Float(float + count as f64))));
            }
            _ => return refuse!(TypeError, "a {} and an int have no sum", self.kind()),
        };
        Ok(match (sum, self) {
            (Some(sum), _) => Version::Sum(Self::Atom(Value::Integer(sum))),
            (None, Self::Atom(Value::Integer(base))) => Version::Past(base.clone(), count),
            (None, _) => {
                unreachable!("a boolean and a count sum within the digits an integer holds")
            }
        })
    }

    fn positive(&self) -> Result<bool, Refusal> {
        let zero = Value::Integer(Integer::from(0u64));
        let above = match self {
            Self::Atom(value) => python::less(&zero, value),
            _ => None,
        };
        above.map_or_else(
            || refuse!(TypeError, "a {} has no order against 0", self.kind()),
            Ok,
        )
    }

    fn str(&self) -> Text {
        match self {
            Self::Atom(value) => python::str_of(value),
            _ => Text::from(self.repr()),
        }
    }

    fn repr(&self) -> String {
        let (open, close, members) = match self {
            Self::Atom(value) => return python::repr(value),
            Self::Seq(items) if items.len() == 1 => ("(", ",)", vec![items[0].repr()]),
            Self::Seq(items) => ("(", ")", items.iter().map(Self::repr).collect()),
            Self::Map(entries) => {
                let entries = entries
                    .iter()
                    .map(|(key, held)| format!("{}: {}", key.repr(), held.repr()));
                ("{", "}", entries.collect())
            }
        };
        format!("{open}{}{close}", members.join(", "))
    }
}

fn index(key: &Plain, len: usize, of: &Plain) -> Result<usize, Refusal> {
    let digits = match key {
        Plain::Atom(Value::Integer(integer)) => integer.to_string(),
        Plain::Atom(Value::Bool(flag)) => u8::from(*flag).to_string(),
        _ => {
            return refuse!(
                TypeError,
                "a {} takes an int index, not a {}",
                of.kind(),
                key.kind()
            );
        }
    };
    let at = digits
        .parse::<i128>()
        .ok()
        .map(|at| if at < 0 { at + len as i128 } else { at });
    match at
        .and_then(|at| usize::try_from(at).ok())
        .filter(|&at| at < len)
    {
        Some(at) => Ok(at),
        None => refuse!(
            IndexError,
            "the index {digits} is outside a {} of {len}",
            of.kind()
        ),
    }
}

/// `states` must contain one complete trace in trace order. `Ok(None)` means every step fell outside
/// the rule set.
pub fn left_out(states: &[Value]) -> Result<Option<Text>, Refusal> {
    let states = states.iter().map(plain).collect::<Result<Vec<_>, _>>()?;
    let (mut attached, mut named, mut settled) = (Vec::new(), Vec::new(), Vec::new());
    for at in 1..states.len() {
        let (pre, post) = (states[at - 1].get(STATE)?, states[at].get(STATE)?);
        let ev = post.get("ev")?;
        let (p, act, op, pc) = (
            ev.get("proc")?,
            ev.get("act")?,
            ev.get("op")?,
            ev.get("pc")?,
        );
        let before = pre.get("procs")?.at(&p)?;
        if let Some(reason) = attach_reason(&states, at, &mut attached)? {
            return Ok(Some(reason));
        }
        if let Some(reason) = provision_reason(&pre, &ev, at, &attached)? {
            return Ok(Some(reason));
        }
        let shard = ev.get("shard")?;
        if act.is(&["read"]) && op.is(&RETIREMENTS) && pc.is(&["named"]) {
            let version = version(&pre, &shard, &settled)?;
            insert(&mut named, p.clone(), version)?;
        }
        if !settles(&pre, &ev)? {
            continue;
        }
        if pc.is(&["retire"]) {
            let version = version(&pre, &shard, &settled)?;
            let earlier = find(&named, &p)?.map(|slot| &named[slot].1);
            if !earlier.is_some_and(|earlier| version.equal(earlier)) {
                let writes = "a shard write precedes the settling write of process ";
                return Ok(Some(text!("state ", at, ": ", writes, p.str())));
            }
        }
        if pre
            .get("shards")?
            .at(&shard)?
            .get("spare")?
            .equal(&before.get("vol")?)
        {
            let clears = " clears the spare it retired";
            let settling = "the settling write of process ";
            return Ok(Some(text!("state ", at, ": ", settling, p.str(), clears)));
        }
        if let Some(reason) = flip_reason(&states, at, &p, &shard)? {
            return Ok(Some(reason));
        }
        let count = count(&settled, &shard)?;
        insert(&mut settled, shard, count.saturating_add(1))?;
    }
    Ok(None)
}

fn version(pre: &Plain, shard: &Plain, settled: &[(Plain, u64)]) -> Result<Version, Refusal> {
    let ver = pre.get("shards")?.at(shard)?.get("ver")?;
    ver.plus(count(settled, shard)?)
}

fn count(settled: &[(Plain, u64)], shard: &Plain) -> Result<u64, Refusal> {
    Ok(find(settled, shard)?.map_or(0, |slot| settled[slot].1))
}

fn items(procs: &Plain) -> Result<&[(Plain, Plain)], Refusal> {
    match procs {
        Plain::Map(entries) => Ok(entries),
        _ => refuse!(AttributeError, "a {} holds no items", procs.kind()),
    }
}

fn attach_reason(
    states: &[Plain],
    at: usize,
    attached: &mut Vec<(Plain, ())>,
) -> Result<Option<Text>, Refusal> {
    let (pre, post) = (states[at - 1].get(STATE)?, states[at].get(STATE)?);
    let ev = post.get("ev")?;
    let (p, act, op, pc, res) = (
        ev.get("proc")?,
        ev.get("act")?,
        ev.get("op")?,
        ev.get("pc")?,
        ev.get("res")?,
    );
    let before = pre.get("procs")?.at(&p)?;
    let creates =
        |stage: &str, ends: &str| op.is(&["create"]) && pc.is(&[stage]) && res.is(&[ends]);
    let attach = if act.is(&["begin", "typed"]) && op.is(&["flip"]) {
        post.get("procs")?.at(&p)?.get("vol")?
    } else if act.is(&["write"]) && creates("record", "record") {
        before.get("vol")?
    } else if act.is(&["read"]) && creates("shard", "created") {
        before.get("rc")?.get("vol")?
    } else if act.is(&["read"]) && creates("reread", "created") {
        before.get("vol")?
    } else {
        return Ok(None);
    };
    if matches!(attach, Plain::Atom(Value::Null))
        || find(attached, &attach)?.is_some()
        || !post
            .get("vrecs")?
            .at(&attach)?
            .get("state")?
            .equals(PROVISIONED)
    {
        return Ok(None);
    }
    attached.push((attach.clone(), ()));
    let procs = pre.get("procs")?;
    for (q, proc) in items(&procs)? {
        if !q.equal(&p)
            && proc.get("op")?.is(&["abandon"])
            && proc.get("vol")?.equal(&attach)
            && proc.get("pc")?.is(&["named", "retire"])
            && commits(states, at, q, Owed::Retirement)?
        {
            let precedes = " precedes the retirement write of process ";
            let attaches = "the attach of volume ";
            return Ok(Some(text!(
                "state ",
                at,
                ": ",
                attaches,
                attach.str(),
                precedes,
                q.str()
            )));
        }
        if proc.get("shard")?.equal(&attach)
            && proc.get("dver")?.positive()?
            && commits(states, at, q, Owed::Naming)?
        {
            let precedes = " precedes the naming write of process ";
            let attaches = "the attach of volume ";
            return Ok(Some(text!(
                "state ",
                at,
                ": ",
                attaches,
                attach.str(),
                precedes,
                q.str()
            )));
        }
    }
    Ok(None)
}

enum Version {
    Sum(Plain),
    Past(Integer, u64),
}

impl Version {
    fn equal(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Sum(one), Self::Sum(two)) => one.equal(two),
            (Self::Past(one, m), Self::Past(two, n)) => {
                let (low, high, gap) = if m >= n {
                    (one, two, m - n)
                } else {
                    (two, one, n - m)
                };
                Integer::sum([low, &Integer::from(gap)]).is_some_and(|sum| sum == *high)
            }
            _ => false,
        }
    }
}

enum Owed {
    Retirement,
    Naming,
}

fn commits(states: &[Plain], at: usize, q: &Plain, owed: Owed) -> Result<bool, Refusal> {
    let (pc, op, member) = match owed {
        Owed::Retirement => ("retire", "abandon", "vol"),
        Owed::Naming => ("displace", "flip", "shard"),
    };
    for index in at + 1..states.len() {
        let (before, after) = (states[index - 1].get(STATE)?, states[index].get(STATE)?);
        let ev = after.get("ev")?;
        if ev.get("proc")?.equal(q) && ev.get("pc")?.is(&[pc]) {
            let act = ev.get("act")?;
            if act.is(&["write"]) {
                return Ok(!ev.get("res")?.is(&["condition"]));
            }
            if act.is(&["unknown"]) {
                let vol = before.get("procs")?.at(q)?.get(member)?;
                let now = after.get("vrecs")?.at(&vol)?;
                return Ok(!now.equal(&before.get("vrecs")?.at(&vol)?));
            }
        }
        if !after.get("procs")?.at(q)?.get("op")?.is(&[op]) {
            return Ok(false);
        }
    }
    Ok(false)
}

fn provision_reason(
    pre: &Plain,
    ev: &Plain,
    at: usize,
    attached: &[(Plain, ())],
) -> Result<Option<Text>, Refusal> {
    let vol = pre.get("procs")?.at(&ev.get("proc")?)?.get("vol")?;
    let (act, op, pc) = (ev.get("act")?, ev.get("op")?, ev.get("pc")?);
    if act.is(&["read"])
        && op.is(&["create"])
        && pc.is(&["provRead"])
        && find(attached, &vol)?.is_some()
        && pre
            .get("vrecs")?
            .at(&vol)?
            .get("state")?
            .equals(PROVISIONED)
    {
        let read = "a provision read of volume ";
        return Ok(Some(text!(
            "state ",
            at,
            ": ",
            read,
            vol.str(),
            ", whose attach is written"
        )));
    }
    Ok(None)
}

fn settles(pre: &Plain, ev: &Plain) -> Result<bool, Refusal> {
    let (act, op, pc) = (ev.get("act")?, ev.get("op")?, ev.get("pc")?);
    let vol = pre.get("procs")?.at(&ev.get("proc")?)?.get("vol")?;
    let fields = [&act, &op, &pc, &ev.get("res")?];
    let writes = |form: &[&str; 4]| {
        fields
            .iter()
            .zip(form)
            .all(|(field, word)| field.is(&[word]))
    };
    Ok(SETTLING.iter().any(writes)
        || (act.is(&["read"])
            && op.is(&["abandon"])
            && pc.is(&["volume"])
            && pre.get("vrecs")?.at(&vol)?.get("state")?.equals(RETIRED)))
}

fn flip_reason(
    states: &[Plain],
    at: usize,
    p: &Plain,
    shard: &Plain,
) -> Result<Option<Text>, Refusal> {
    let procs = states[at - 1].get(STATE)?.get("procs")?;
    for (q, proc) in items(&procs)? {
        if q.equal(p)
            || !proc.get("op")?.is(&["flip"])
            || !proc.get("shard")?.equal(shard)
            || proc.get("pc")?.is(&["shard", "reread"])
        {
            continue;
        }
        for later in &states[at + 1..] {
            let after = later.get(STATE)?;
            let ev = after.get("ev")?;
            let mut rereads = false;
            if ev.get("proc")?.equal(q) {
                let (act, pc) = (ev.get("act")?, ev.get("pc")?);
                if act.is(&["write", "unknown"]) && pc.is(&["spare", "flip"]) {
                    let settling = "the settling write of process ";
                    let writes = " precedes a shard write of process ";
                    return Ok(Some(text!(
                        "state ",
                        at,
                        ": ",
                        settling,
                        p.str(),
                        writes,
                        q.str()
                    )));
                }
                rereads = act.is(&["read"]) && pc.is(&["reread"]);
            }
            if rereads || !after.get("procs")?.at(q)?.get("op")?.is(&["flip"]) {
                break;
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "loss_tests.rs"]
mod tests;
