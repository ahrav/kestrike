//! Reads each page's reply even when its chain is broken: a capture fault prevents a pass but cannot erase a reach.

use std::collections::{BTreeMap, HashSet};

use super::record::{self, Reach};
use super::{Lines, MAX_ITEMS, Stop};
use crate::json::{self, Integer, Object, Value};

fn malformed(why: impl std::fmt::Display) -> Stop {
    Stop(4, format!("cut or malformed capture: {why}"))
}

fn chain(why: &str) -> Stop {
    Stop(5, format!("incomplete page chain: {why}"))
}

fn line(bytes: &[u8]) -> Result<Object, Stop> {
    let text = std::str::from_utf8(bytes).map_err(malformed)?;
    match json::parse_strict(text).map_err(malformed)? {
        Value::Object(o) => Ok(o),
        _ => Err(malformed("expected one object on the line")),
    }
}

fn string(v: Option<&Value>) -> Option<&str> {
    match v? {
        Value::String(s) => s.to_str().filter(|s| !s.is_empty()),
        _ => None,
    }
}

fn attribute<'a>(item: &'a Object, name: &str, ty: &str) -> Option<&'a str> {
    match item.get(name)? {
        Value::Object(attr) if attr.len() == 1 => string(attr.get(ty)),
        _ => None,
    }
}

fn next_token(reply: &Object) -> Result<Option<&str>, Stop> {
    let last_key = match reply.get("LastEvaluatedKey") {
        None => false,
        Some(Value::Object(k)) => !k.is_empty(),
        _ => return Err(chain("invalid LastEvaluatedKey")),
    };
    match reply.get("NextToken") {
        None if last_key => Err(chain("LastEvaluatedKey without NextToken")),
        None => Ok(None),
        token => string(token)
            .map(Some)
            .ok_or_else(|| chain("invalid NextToken")),
    }
}

#[derive(Default)]
struct Table {
    keys: HashSet<String>,
    others: BTreeMap<String, usize>,
    count: usize,
    shards: usize,
    by_format: usize,
    singles: usize,
    first_single: Option<String>,
    capture_fault: Option<Stop>,
    record_fault: Option<Stop>,
}

impl Table {
    fn items(&mut self, page: &Object, reply: &Object, out: &mut Lines<'_>) -> Result<(), Stop> {
        let Some(Value::Array(items)) = reply.get("Items") else {
            return Err(Stop(13, "page items: missing Items array".into()));
        };
        if !matches!(page.get("count"), Some(Value::Integer(n)) if *n == Integer::from(items.len()))
        {
            self.capture_fault
                .get_or_insert_with(|| Stop(13, "page items: count does not match Items".into()));
        }
        for value in items {
            if self.count == MAX_ITEMS {
                return Err(Stop(14, format!("item count exceeds {MAX_ITEMS}")));
            }
            self.count += 1;
            if let Value::Object(item) = value
                && let Some(key) = attribute(item, "pk", "S")
            {
                self.item(key, item, out);
            } else {
                self.capture_fault
                    .get_or_insert_with(|| Stop(13, "page items: expected pk.S".into()));
            }
        }
        Ok(())
    }

    fn item(&mut self, key: &str, item: &Object, out: &mut Lines<'_>) {
        if !self.keys.insert(key.to_owned()) {
            self.record_fault
                .get_or_insert_with(|| Stop(12, format!("duplicate key: {}", key.escape_debug())));
        }
        if !key.starts_with("shard#") {
            let kind = key.split_once('#').map_or(key, |(kind, _)| kind);
            *self.others.entry(kind.to_owned()).or_default() += 1;
            return;
        }
        self.shards += 1;
        let (reach, fault) = record::row(key, attribute(item, "val", "B"), out);
        if let Some(fault) = fault {
            self.record_fault.get_or_insert(fault);
        }
        match reach {
            Some(Reach::ByFormat) => self.by_format += 1,
            Some(Reach::Single(word)) => {
                self.singles += 1;
                self.first_single.get_or_insert_with(|| {
                    format!("single-host reach: {} {word}", key.escape_debug())
                });
            }
            Some(Reach::Unknown(_)) | None => (),
        }
    }

    fn finish(self, mut out: Lines<'_>) -> Result<(), Stop> {
        for (kind, count) in self.others {
            out.line(format_args!("kind={} count={count}", kind.escape_debug()));
        }
        let mut fault = self.capture_fault.or(self.record_fault);
        if fault.is_none() && self.shards == 0 {
            fault = Some(Stop(3, "no shard record was seen".into()));
        }
        if fault.is_none() && self.first_single.is_none() {
            out.line(format_args!(
                "all shard records are shared: {}; by the format: {}",
                self.shards, self.by_format
            ));
        }
        let mut fault = out.finish().or(fault);
        if let Some(first) = self.first_single {
            let single = format!("{first}; single-host count: {}", self.singles);
            if let Some(Stop(_, reason)) = &mut fault {
                reason.push_str("; ");
                reason.push_str(&single);
            } else {
                fault = Some(Stop(1, single));
            }
        }
        fault.map_or(Ok(()), Err)
    }
}
pub(super) fn judge(bytes: &[u8], mut out: Lines<'_>) -> Result<(), Stop> {
    let mut table = Table::default();
    if !bytes.ends_with(b"\n") {
        table.capture_fault = Some(malformed("missing end of line"));
    }
    let mut lines = bytes
        .split_inclusive(|&b| b == b'\n')
        .enumerate()
        .peekable();
    let mut expected = None;
    let mut tokens = HashSet::new();
    let mut saw_page = false;
    while let Some((index, bytes)) = lines.next() {
        let page = match line(bytes) {
            Ok(object) => object,
            Err(fault) => {
                table.capture_fault.get_or_insert(fault);
                continue;
            }
        };
        if index == 0 {
            let region = string(page.get("region")).filter(|s| !s.trim().is_empty());
            let name = string(page.get("table")).filter(|s| !s.trim().is_empty());
            if let (Some(region), Some(name)) = (region, name)
                && page.len() == 2
            {
                out.line(format_args!(
                    "region: {}\ntable: {}",
                    region.escape_debug(),
                    name.escape_debug()
                ));
                continue;
            }
            table
                .capture_fault
                .get_or_insert_with(|| malformed("header must name the region and table"));
            if page.get("reply").is_none() {
                continue;
            }
        }
        saw_page = true;
        let follows = match page.get("input") {
            Some(Value::Null) => expected.is_none(),
            value => string(value).is_some_and(|token| Some(token) == expected.as_deref()),
        };
        if !follows {
            table
                .capture_fault
                .get_or_insert_with(|| chain("input token does not follow previous page"));
        }
        let Some(Value::Object(reply)) = page.get("reply") else {
            table
                .capture_fault
                .get_or_insert_with(|| malformed("missing page reply"));
            continue;
        };
        match next_token(reply) {
            Err(fault) => {
                table.capture_fault.get_or_insert(fault);
            }
            Ok(next) => {
                if let Some(token) = next
                    && !tokens.insert(token.to_owned())
                {
                    table
                        .capture_fault
                        .get_or_insert_with(|| chain("repeated continuation token"));
                }
                if next.is_some() != lines.peek().is_some() {
                    table.capture_fault.get_or_insert_with(|| {
                        chain(if next.is_some() {
                            "missing next page"
                        } else {
                            "page after terminal reply"
                        })
                    });
                }
                expected = next.map(str::to_owned);
            }
        }
        if let Err(fault) = table.items(&page, reply, &mut out) {
            if fault.0 == 14 {
                table.capture_fault = Some(fault);
                break;
            }
            table.capture_fault.get_or_insert(fault);
        }
    }
    if !saw_page {
        table
            .capture_fault
            .get_or_insert_with(|| chain("no first page"));
    }
    table.finish(out)
}
