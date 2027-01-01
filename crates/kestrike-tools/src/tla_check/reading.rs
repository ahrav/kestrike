//! The digests that a registry records of cited texts, with the line of the person or model who read each. Two
//! registries hold such entries, each under the name of its text: `verification/models/definitions.json` for the actions
//! of the enrolled models, and the member `theorems` of the Verus trust inventory for the credited theorems.
//!
//! An entry holds `digest`, that of the text, and `words`, that of the words which cite it: an action's row, or the
//! sentence of a theorem. Behind a reading it holds `reader`, `read` and `says` as well. Where the text changed, `was`
//! is the digest that the change left, and `says` is the reader's one sentence on whether the text promises the same as
//! before or less.

use std::collections::HashSet;

use crate::json::{self, Object, Value};
use crate::python::hexdigest;
use crate::text::{Text, is_space};

/// The members of a reading. An entry holds all of them or none, and `was` with them alone.
const READING: [&str; 3] = ["reader", "read", "says"];

/// What the digests of an entry are as the sources stand.
pub(crate) struct Now {
    pub(crate) digest: String,
    pub(crate) words: String,
}

/// The digest of the words that cite a text: the SHA-256 of `cited` as one line of JSON with its members in order.
pub(crate) fn words(cited: &Value) -> String {
    hexdigest(json::line_sorted(cited).as_bytes())
}

/// What `entries` lacks, one line for each fault: an entry of none of `cited`, and a cited name whose entry does not
/// record the digests that `now` gives.
pub(crate) fn gaps<'t>(
    entries: &Object,
    cited: impl Iterator<Item = &'t Text>,
    now: impl Fn(&Text) -> Option<Now>,
) -> Vec<String> {
    let cited: Vec<&Text> = cited.collect();
    let known: HashSet<&Text> = cited.iter().copied().collect();
    let strange = entries.iter().filter(|(name, _)| !known.contains(name));
    let mut gaps: Vec<String> = strange
        .map(|(name, _)| format!("{name}: the entry names nothing that is cited"))
        .collect();
    for name in cited {
        let found = match now(name) {
            None => vec!["no source defines it".to_owned()],
            Some(now) => faults(entries.get_text(name), &now),
        };
        gaps.extend(found.iter().map(|fault| format!("{name}: {fault}")));
    }
    gaps
}

fn faults(entry: Option<&Value>, now: &Now) -> Vec<String> {
    let none = Object::new();
    let entry = match entry {
        None => &none,
        Some(Value::Object(entry)) => entry,
        Some(_) => return vec!["the entry is no object".to_owned()],
    };
    if let Err(reason) = shaped(entry) {
        return vec![reason.to_owned()];
    }
    let held = |key: &str, now: &str| match entry.get(key) {
        Some(Value::String(digest)) => Some(*digest == now),
        _ => None,
    };
    let text = match held("digest", &now.digest) {
        Some(true) => None,
        Some(false) => Some(
            "its text, or one that it reaches by name, changed; read the old text and the new one",
        ),
        None => Some("no entry records its digest; read the text"),
    };
    let words = match held("words", &now.words) {
        Some(true) => None,
        Some(false) => Some("the words that cite it changed; hold them to the text"),
        None => {
            Some("no entry records the digest of the words that cite it; hold them to the text")
        }
    };
    let text = text.map(|found| format!("{found}, then record the current digest {}", now.digest));
    let words =
        words.map(|found| format!("{found}, then record as words the digest {}", now.words));
    text.into_iter().chain(words).collect()
}

/// Whether the members of `entry` have their form.
fn shaped(entry: &Object) -> Result<(), &'static str> {
    let known = |key: &Text| {
        ["digest", "words", "was"]
            .iter()
            .chain(&READING)
            .any(|name| *key == *name)
    };
    if !entry.iter().all(|(key, _)| known(key)) {
        return Err("the entry holds a member beside its digests and the reading of it");
    }
    let text = |key| match entry.get(key) {
        Some(Value::String(text)) if text.code_points().any(|code| !is_space(code)) => Some(text),
        _ => None,
    };
    let digest = text("digest").filter(|digest| hex64(digest));
    let broken = |key| entry.get(key).is_some() && !text(key).is_some_and(hex64);
    if broken("digest") || broken("words") {
        return Err("the entry holds a digest that is not 64 lowercase hex digits");
    }
    let changed = entry.get("was").is_some();
    if !changed && READING.iter().all(|key| entry.get(key).is_none()) {
        return Ok(());
    }
    let ([Some(_), Some(read), Some(_)], Some(digest)) = (READING.map(text), digest) else {
        return Err(
            "the entry holds no whole reading: a reader, the day read and what he says, each a text beside the digest",
        );
    };
    if !day(read) {
        return Err("the entry's reading has no day in the form YYYY-MM-DD");
    }
    if changed && !text("was").is_some_and(|was| hex64(was) && was != digest) {
        return Err("the entry names no other digest that was, in 64 lowercase hex digits");
    }
    Ok(())
}

/// What `new` lacks beside `old`, the same entry at the base. A digest that moved needs the reading of that change, whose
/// `was` is the digest at the base. Where the citing words alone moved, the base's reading is one of other words.
pub(crate) fn unread(old: &Object, new: &Object) -> Option<&'static str> {
    let moved = |key| old.get(key).is_some() && old.get(key) != new.get(key);
    if moved("digest") {
        return (old.get("digest") != new.get("was")).then_some(
            "the digest is another than the base's, and the entry names no reading of that change: a reader, the \
             day, what he says and the base's digest as the one that was",
        );
    }
    let read = READING.iter().all(|key| old.get(key) == new.get(key));
    (moved("words") && old.get("reader").is_some() && read).then_some(
        "the words that cite the text are others than the base's, and the entry keeps the reading of the base's words",
    )
}

fn hex64(digest: &Text) -> bool {
    let hex = |code| matches!(code, 0x30..=0x39 | 0x61..=0x66);
    digest.len() == 64 && digest.code_points().all(hex)
}

fn day(text: &Text) -> bool {
    text.to_str().is_some_and(|text| {
        let form = |(at, byte): (usize, u8)| match at {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        };
        text.len() == 10 && text.bytes().enumerate().all(form)
    })
}
