use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::{Judged, refuse};

const READ_LIMIT: u64 = 64 << 20;

pub fn regular(path: &Path) -> Judged<File> {
    let shown = path.display();
    let fail = |error: std::io::Error| refuse(format!("{shown}: {error}"));
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(fail)?;
    if !file.metadata().map_err(fail)?.is_file() {
        return Err(refuse(format!("{shown} is no regular file")));
    }
    Ok(file)
}

pub fn read(path: &Path) -> Judged<Vec<u8>> {
    let shown = path.display();
    let fail = |error: std::io::Error| refuse(format!("{shown}: {error}"));
    let mut file = regular(path)?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(READ_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(fail)?;
    if bytes.len() as u64 > READ_LIMIT {
        return Err(refuse(format!(
            "{shown} holds more than {READ_LIMIT} bytes"
        )));
    }
    Ok(bytes)
}

pub fn text(path: &Path) -> Judged<String> {
    String::from_utf8(read(path)?).map_err(|_| refuse(format!("{} is not UTF-8", path.display())))
}

struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("a number that is not finite"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom(format!("the key {key} occurs twice")));
            }
            let Strict(value) = map.next_value()?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

pub fn json(path: &Path) -> Judged<Value> {
    parse(&read(path)?, path)
}

pub fn parse(bytes: &[u8], path: &Path) -> Judged<Value> {
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    let parsed = Strict::deserialize(&mut reader).and_then(|Strict(value)| {
        reader.end()?;
        Ok(value)
    });
    parsed.map_err(|error| refuse(format!("{}: {error}", path.display())))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutant {
    pub path: String,
    pub old: String,
    pub new: String,
}

#[derive(Debug)]
pub struct Row {
    pub judge: Vec<String>,
    pub mutant: Option<Mutant>,
}

fn string<'a>(object: &'a Map<String, Value>, key: &str, what: &str) -> Judged<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| refuse(format!("{what} has no string {key}")))
}

pub fn row(ledger: &Path, id: &str) -> Judged<Row> {
    let value = json(ledger)?;
    let rows = value
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse(format!("{} holds no rows list", ledger.display())))?;
    let mut matched = Vec::new();
    for row in rows {
        let object = row
            .as_object()
            .ok_or_else(|| refuse("a row of the ledger is no object"))?;
        let found = object.get("id").and_then(Value::as_str);
        let found = found.ok_or_else(|| refuse("a row of the ledger has no string id"))?;
        if found == id {
            matched.push(object);
        }
    }
    let object = match matched.as_slice() {
        [one] => *one,
        [] => return Err(refuse(format!("the ledger holds no row {id}"))),
        many => return Err(refuse(format!("the ledger holds {} rows {id}", many.len()))),
    };
    let what = format!("row {id}");
    let judge = string(object, "judge", &what)?
        .split_ascii_whitespace()
        .map(str::to_owned)
        .collect();
    let mutant = match object.get("mutant") {
        None => None,
        Some(Value::Object(mutant)) => {
            let what = format!("row {id}'s mutant");
            Some(Mutant {
                path: string(mutant, "path", &what)?.to_owned(),
                old: string(mutant, "old", &what)?.to_owned(),
                new: string(mutant, "new", &what)?.to_owned(),
            })
        }
        Some(_) => return Err(refuse(format!("row {id}'s mutant is no object"))),
    };
    Ok(Row { judge, mutant })
}

/// `uncommented` treats the first `#` that opens `line` or follows a space or a tab as a comment
/// delimiter, even inside quoted text.
fn uncommented(line: &str) -> &str {
    let opens = line
        .char_indices()
        .find(|&(at, c)| c == '#' && (at == 0 || line[..at].ends_with([' ', '\t'])));
    opens.map_or(line, |(at, _)| &line[..at])
}

pub fn pins(project: &Path, wanted: &[&str]) -> Judged<BTreeMap<String, String>> {
    let text = text(project)?;
    let shown = project.display();
    if text
        .match_indices('\r')
        .any(|(at, _)| !text[at + 1..].starts_with('\n'))
    {
        return Err(refuse(format!(
            "{shown} holds a carriage return outside a CRLF line end"
        )));
    }
    let mut found = BTreeMap::new();
    let mut lists = 0;
    let mut inside = false;
    for (number, line) in text.lines().enumerate() {
        let number = number + 1;
        let content = uncommented(line).trim_ascii_end();
        if content.trim_ascii().is_empty() {
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            inside = content == "tools:";
            lists += usize::from(inside);
            continue;
        }
        if !inside {
            continue;
        }
        let words: Vec<&str> = content.split_ascii_whitespace().collect();
        let [dash, name, _, ..] = words.as_slice() else {
            return Err(refuse(format!(
                "{shown}:{number}: a tools item is not `- <name> <version>`"
            )));
        };
        if *dash != "-" {
            return Err(refuse(format!("{shown}:{number}: a malformed tools item")));
        }
        let named = content.trim_ascii_start()[dash.len()..].trim_ascii_start();
        let version = named[name.len()..].trim_ascii_start();
        let spaced = version
            .split(' ')
            .any(|part| part.is_empty() || part.contains(char::is_whitespace));
        if spaced {
            return Err(refuse(format!(
                "{shown}:{number}: a tools item's version holds other space than one between \
                 its words"
            )));
        }
        if found.insert(name.to_string(), version.to_owned()).is_some() {
            return Err(refuse(format!("{shown}:{number}: a repeated tools item")));
        }
    }
    if lists != 1 {
        return Err(refuse(format!("{shown} holds {lists} tools lists")));
    }
    let mut pins = BTreeMap::new();
    for name in wanted {
        let version = found
            .remove(*name)
            .ok_or_else(|| refuse(format!("{shown} pins no version of {name}")))?;
        pins.insert(name.to_string(), version);
    }
    Ok(pins)
}

#[cfg(test)]
#[path = "ledger_tests.rs"]
mod tests;
