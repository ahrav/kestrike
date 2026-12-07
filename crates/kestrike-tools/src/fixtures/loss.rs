//! The fixture writer checks whether the Rust replay covers a trace of `quint/loss.qnt`. In the
//! production code a create and a flip each write an attach record, and a retirement makes a
//! settling write to the shard record. [`left_out`] returns the sentence that names the first step at
//! which such a write changes what a later step of the model reads.
//!
//! [`left_out`] decodes every state with [`plain`] before its walk begins, so a decoding fault in any
//! state refuses the trace. Inside the walk, a sentence found at a step returns ahead of a fault in a
//! member that only a later step reads, and a fault in a member a step reads returns ahead of a later
//! step's sentence.
//!
//! Values compare, look up and hash as Python's do: `1`, `true` and `1.0` are one value and one key,
//! map equality ignores the order of entries, sequence equality keeps the order of members, and a map
//! used as a key is a type fault.

use std::fmt;
use std::rc::Rc;

use crate::json::{Integer, MAX_DEPTH, Value};
use crate::python;
use crate::text::Text;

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
pub enum Plain {
    /// A JSON text, number, boolean or `null`.
    Atom(Value),
    Seq(Rc<[Plain]>),
    Map(Rc<[(Plain, Plain)]>),
}

/// The class of a [`Refusal`], named for the Python exception that the same fault raises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Key,
    Type,
    Value,
    Index,
    Attribute,
    Recursion,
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
pub fn plain(value: &Value) -> Result<Plain, Refusal> {
    decode(value, 0)
}

fn decode(value: &Value, depth: usize) -> Result<Plain, Refusal> {
    if depth > MAX_DEPTH {
        return refuse!(Recursion, "a value nested deeper than {MAX_DEPTH} levels");
    }
    let object = match value {
        Value::Object(object) => object,
        Value::Array(items) => return sequence(items, depth),
        _ => return Ok(Plain::Atom(value.clone())),
    };
    let mut members = object.iter();
    if let (Some((key, held)), None) = (members.next(), members.next()) {
        if *key == "#bigint" {
            return match (held, python::int(held)) {
                (Value::Array(_) | Value::Object(_) | Value::Null, _) => {
                    refuse!(Type, "int() of a {}", python::type_name(held))
                }
                (_, Ok(integer)) => Ok(Plain::Atom(Value::Integer(integer))),
                (_, Err(words)) => refuse!(Value, "{words}"),
            };
        }
        if *key == "#map" {
            let mut map = Vec::new();
            for pair in members_of(held)?.iter() {
                let pair = members_of(pair)?;
                let [key, member] = &*pair else {
                    return refuse!(Value, "a pair of a map holds {} members", pair.len());
                };
                let key = decode(key, depth + 1)?;
                let member = decode(member, depth + 1)?;
                insert(&mut map, key, member)?;
            }
            return Ok(Plain::Map(map.into()));
        }
        if *key == "#set" || *key == "#tup" {
            return sequence(&members_of(held)?, depth);
        }
    }
    let members = object.iter().map(|(key, held)| {
        Ok((
            Plain::Atom(Value::String(key.clone())),
            decode(held, depth + 1)?,
        ))
    });
    Ok(Plain::Map(members.collect::<Result<Vec<_>, _>>()?.into()))
}

fn sequence(items: &[Value], depth: usize) -> Result<Plain, Refusal> {
    let items = items.iter().map(|item| decode(item, depth + 1));
    Ok(Plain::Seq(items.collect::<Result<Vec<_>, _>>()?.into()))
}

fn members_of(value: &Value) -> Result<std::borrow::Cow<'_, [Value]>, Refusal> {
    python::iterated(value).map_or_else(
        || refuse!(Type, "a {} holds no members", python::type_name(value)),
        Ok,
    )
}

fn find<T>(entries: &[(Plain, T)], key: &Plain) -> Result<Option<usize>, Refusal> {
    if !key.hashable() {
        return refuse!(Type, "a {} is unhashable", key.kind());
    }
    Ok(entries.iter().position(|(held, _)| held.equal(key, true)))
}

fn insert<T>(entries: &mut Vec<(Plain, T)>, key: Plain, value: T) -> Result<(), Refusal> {
    match find(entries, &key)? {
        Some(at) => entries[at].1 = value,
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

    fn equal(&self, other: &Self, member: bool) -> bool {
        match (self, other) {
            (Self::Atom(left), Self::Atom(right)) if member => python::same(left, right),
            (Self::Atom(left), Self::Atom(right)) => python::equal(left, right),
            (Self::Seq(left), Self::Seq(right)) => {
                left.len() == right.len()
                    && left.iter().zip(right.iter()).all(|(l, r)| l.equal(r, true))
            }
            (Self::Map(left), Self::Map(right)) => {
                left.len() == right.len()
                    && left.iter().all(|(key, held)| match find(right, key) {
                        Ok(Some(at)) => held.equal(&right[at].1, true),
                        _ => false,
                    })
            }
            _ => false,
        }
    }

    fn at(&self, key: &Self) -> Result<Self, Refusal> {
        match self {
            Self::Map(entries) => match find(entries, key)? {
                Some(at) => Ok(entries[at].1.clone()),
                None => refuse!(Key, "no key {}", key.repr()),
            },
            Self::Seq(items) => Ok(items[index(key, items.len(), self)?].clone()),
            Self::Atom(Value::String(text)) => {
                let code = text.code_points().nth(index(key, text.len(), self)?);
                let code = code.and_then(|code| Text::from_code_points([code]));
                Ok(Self::Atom(Value::String(
                    code.expect("a code point of the text"),
                )))
            }
            Self::Atom(_) => refuse!(Type, "a {} takes no key", self.kind()),
        }
    }

    fn get(&self, key: &str) -> Result<Self, Refusal> {
        self.at(&Self::Atom(Value::String(Text::from(key))))
    }

    fn is(&self, texts: &[&str]) -> bool {
        matches!(self, Self::Atom(Value::String(held)) if texts.iter().any(|text| *held == *text))
    }

    fn equals(&self, number: u64) -> bool {
        self.equal(&Self::Atom(Value::Integer(Integer::from(number))), false)
    }

    fn plus(&self, count: u64) -> Result<Self, Refusal> {
        let whole = Integer::from(count);
        let sum = match self {
            Self::Atom(Value::Integer(integer)) => Integer::sum([integer, &whole]),
            Self::Atom(Value::Bool(flag)) => {
                Integer::sum([&Integer::from(u64::from(*flag)), &whole])
            }
            Self::Atom(Value::Float(float)) => {
                return Ok(Self::Atom(Value::Float(float + count as f64)));
            }
            _ => return refuse!(Type, "a {} and an int have no sum", self.kind()),
        };
        sum.map_or_else(
            || refuse!(Value, "a sum past the digits an integer holds"),
            |sum| Ok(Self::Atom(Value::Integer(sum))),
        )
    }

    fn positive(&self) -> Result<bool, Refusal> {
        let zero = Value::Integer(Integer::from(0u64));
        let above = match self {
            Self::Atom(value) => python::less(&zero, value),
            _ => None,
        };
        above.map_or_else(
            || refuse!(Type, "a {} has no order against 0", self.kind()),
            Ok,
        )
    }

    fn str(&self) -> Text {
        match self {
            Self::Atom(value) => python::str_of(value),
            _ => Text::from(self.repr()),
        }
    }

    pub fn repr(&self) -> String {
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
                Type,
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
            Index,
            "the index {digits} is outside a {} of {len}",
            of.kind()
        ),
    }
}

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
            let earlier = find(&named, &p)?.map(|at| &named[at].1);
            if !earlier.is_some_and(|earlier| version.equal(earlier, false)) {
                return said(
                    at,
                    &[("a shard write precedes the settling write of process ", &p)],
                    "",
                );
            }
        }
        if pre
            .get("shards")?
            .at(&shard)?
            .get("spare")?
            .equal(&before.get("vol")?, false)
        {
            let clears = " clears the spare it retired";
            return said(at, &[("the settling write of process ", &p)], clears);
        }
        if let Some(reason) = flip_reason(&states, at, &p, &shard)? {
            return Ok(Some(reason));
        }
        let count = count(&settled, &shard)?;
        insert(&mut settled, shard, count.saturating_add(1))?;
    }
    Ok(None)
}

fn version(pre: &Plain, shard: &Plain, settled: &[(Plain, u64)]) -> Result<Plain, Refusal> {
    let ver = pre.get("shards")?.at(shard)?.get("ver")?;
    ver.plus(count(settled, shard)?)
}

fn count(settled: &[(Plain, u64)], shard: &Plain) -> Result<u64, Refusal> {
    Ok(find(settled, shard)?.map_or(0, |at| settled[at].1))
}

fn said(at: usize, parts: &[(&str, &Plain)], tail: &str) -> Result<Option<Text>, Refusal> {
    let mut text = Text::from(format!("state {at}: "));
    for (words, value) in parts {
        text.push_str(words);
        text.push_text(&value.str());
    }
    text.push_str(tail);
    Ok(Some(text))
}

fn items(procs: &Plain) -> Result<&[(Plain, Plain)], Refusal> {
    match procs {
        Plain::Map(entries) => Ok(entries),
        _ => refuse!(Attribute, "a {} holds no items", procs.kind()),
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
    let creates = |at: &str, ends: &str| op.is(&["create"]) && pc.is(&[at]) && res.is(&[ends]);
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
        let volume = ("the attach of volume ", &attach);
        if !q.equal(&p, false)
            && proc.get("op")?.is(&["abandon"])
            && proc.get("vol")?.equal(&attach, false)
            && proc.get("pc")?.is(&["named", "retire"])
            && commits(states, at, q, Owed::Retirement)?
        {
            return said(
                at,
                &[volume, (" precedes the retirement write of process ", q)],
                "",
            );
        }
        if proc.get("shard")?.equal(&attach, false)
            && proc.get("dver")?.positive()?
            && commits(states, at, q, Owed::Naming)?
        {
            return said(
                at,
                &[volume, (" precedes the naming write of process ", q)],
                "",
            );
        }
    }
    Ok(None)
}

#[derive(Clone, Copy)]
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
        if ev.get("proc")?.equal(q, false)
            && ev.get("pc")?.is(&[pc])
            && ev.get("act")?.is(&["write"])
        {
            return Ok(!ev.get("res")?.is(&["condition"]));
        }
        if ev.get("proc")?.equal(q, false)
            && ev.get("pc")?.is(&[pc])
            && ev.get("act")?.is(&["unknown"])
        {
            let vol = before.get("procs")?.at(q)?.get(member)?;
            let now = after.get("vrecs")?.at(&vol)?;
            return Ok(!now.equal(&before.get("vrecs")?.at(&vol)?, false));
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
        return said(
            at,
            &[("a provision read of volume ", &vol)],
            ", whose attach is written",
        );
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
        if q.equal(p, false)
            || !proc.get("op")?.is(&["flip"])
            || !proc.get("shard")?.equal(shard, false)
            || proc.get("pc")?.is(&["shard", "reread"])
        {
            continue;
        }
        for later in &states[at + 1..] {
            let (after, writes) = (later.get(STATE)?, ["write", "unknown"]);
            let mine = after.get("ev")?.get("proc")?.equal(q, false);
            if mine
                && after.get("ev")?.get("act")?.is(&writes)
                && after.get("ev")?.get("pc")?.is(&["spare", "flip"])
            {
                let settling = ("the settling write of process ", p);
                return said(
                    at,
                    &[settling, (" precedes a shard write of process ", q)],
                    "",
                );
            }
            let rereads = mine && {
                let (act, pc) = (after.get("ev")?.get("act")?, after.get("ev")?.get("pc")?);
                act.is(&["read"]) && pc.is(&["reread"])
            };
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
