//! The harness reads the worker's capability listing for the profiles a run sweeps and records each
//! swept profile's line in the run record.

use std::collections::BTreeMap;

use crate::json::{Object, Text, Value};

/// What the listing says of one profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The value of the first `class=` field of the profile's line, empty for a line without one.
    pub class: Text,
    pub cluster: bool,
    /// The words behind the profile's name on its `fails:` line.
    pub fails: Option<Text>,
}

impl Line {
    pub fn value(&self) -> Value {
        let mut line = Object::new();
        line.insert("class", Value::String(self.class.clone()));
        line.insert("cluster", Value::Bool(self.cluster));
        let fails = self.fails.clone().map_or(Value::Null, Value::String);
        line.insert("fails", fails);
        Value::Object(line)
    }
}

/// `cut` splits `text` at the first `separator`, and returns `text` whole with an empty rest where
/// it holds none.
fn cut(text: &Text, separator: &str) -> (Text, Text) {
    let (bytes, separator) = (text.as_bytes(), separator.as_bytes());
    let at = bytes
        .windows(separator.len())
        .position(|window| window == separator);
    let (mut head, mut rest) = (Text::new(), Text::new());
    head.push_range(text, 0..at.unwrap_or(bytes.len()));
    let behind = at.map_or(bytes.len(), |at| at + separator.len());
    rest.push_range(text, behind..bytes.len());
    (head, rest)
}

/// `parse_listing` reads each `profile: <name> <fields>` line, then each `cluster: <name>` and
/// `fails: <name> <words>` line of a listed profile. For each name, the first `profile:` line fixes
/// its position, the last `profile:` line supplies its class, and the last `fails:` line supplies
/// its failure text. Any matching `cluster:` line sets `cluster` to true.
pub fn parse_listing(text: &Text) -> Vec<(Text, Line)> {
    let lines: Vec<(Text, Text)> = (text.splitlines().iter())
        .map(|line| cut(line, ": "))
        .collect();
    let mut listing: Vec<(Text, Line)> = Vec::new();
    let mut places: BTreeMap<Text, usize> = BTreeMap::new();
    for (word, rest) in &lines {
        let fields = rest.split();
        let Some(name) = fields.first().filter(|_| *word == "profile") else {
            continue;
        };
        let class = fields.iter().find_map(|field| {
            let (head, class) = cut(field, "class=");
            head.is_empty().then_some(class)
        });
        let line = Line {
            class: class.unwrap_or_default(),
            cluster: false,
            fails: None,
        };
        match places.get(name) {
            Some(&at) => listing[at].1 = line,
            None => {
                places.insert(name.clone(), listing.len());
                listing.push((name.clone(), line));
            }
        }
    }
    for (word, rest) in &lines {
        let (name, tail) = cut(rest, " ");
        let Some(&at) = places.get(&name) else {
            continue;
        };
        let line = &mut listing[at].1;
        if *word == "cluster" {
            line.cluster = true;
        } else if *word == "fails" {
            line.fails = Some(tail);
        }
    }
    listing
}

/// `swept` returns the profiles a run passes to `--profiles`: the row's set, with a control's
/// `defect` appended only when `defect` is nonempty, appears in `listing`, and is absent from
/// `profiles`.
pub fn swept(profiles: &[String], defect: &str, listing: &[(Text, Line)]) -> Vec<String> {
    let listed = listing.iter().any(|(name, _)| *name == defect);
    let mut swept = profiles.to_vec();
    if !defect.is_empty() && listed && !profiles.iter().any(|profile| profile == defect) {
        swept.push(defect.to_owned());
    }
    swept
}

#[cfg(test)]
#[path = "listing_tests.rs"]
mod tests;
