//! A census judgment reads each surface of the census over one store and gives its refusals, its
//! dispositions and the needs-kernel obligations it reports.

use std::collections::{HashMap, HashSet};

use super::scan::boundary;
use super::serialized::{Refusals, objects};
use super::words::entry_repr;
use super::{End, Store, View, flat};
use crate::classes::{SPACE, WORD, bounded_iter, compiled};
use crate::json::{Object, Value};
use crate::python::{iterated, same, str_of, truthy};
use crate::rust_text::code;
use crate::text::{Text, text};

pub const SURFACES: [&str; 21] = [
    "bind/wc job dispenser",
    "native/containment exchange",
    "native/ena callback flag",
    "native/env once-election",
    "native/registration issuance counter",
    "net/serving signal word",
    "net/client shard route binding",
    "storage/gate word",
    "storage/cache one-shot cutoff",
    "storage/closing cursor",
    "storage/maintain cursor",
    "storage/expire advisory bound",
    "storage/finalize exclusive owner",
    "storage/evict serialized writer",
    "storage/volume/attach election",
    "storage/journal durable prefix",
    "storage/coverage epoch word",
    "storage/coverage positions",
    "storage/journal parked marker",
    "storage/record generation column",
    "storage/readiness word",
];

const DISPOSITIONS: [&str; 3] = ["covered", "serialized", "needs-kernel"];
const COMMON: [&str; 12] = [
    "store",
    "load",
    "swap",
    "fetch_add",
    "cast",
    "into",
    "unwrap",
    "storage",
    "state",
    "tables",
    "live",
    "len",
];
/// The text of a witness by its test and, where its check names a record, that record's job and
/// module.
pub type WitnessSource<'a> = dyn FnMut(&Value, Option<Lane<'_>>) -> Result<Witness, End> + 'a;

/// The members of a witness's record that say where its lane builds the test: `module` is `None`
/// for a record that names none.
#[derive(Clone, Copy, Debug)]
pub struct Lane<'r> {
    pub job: &'r Value,
    pub module: Option<&'r Value>,
}

pub const UNREAD_JOBS: [&str; 4] = ["tlc", "quint", "tag-compare-x86-64", "tag-compare-aarch64"];

/// A witness source's answer for one test: its item text, or no reader for the job of its check.
pub enum Witness {
    Text(String),
    Unread,
}

/// `Values` compares texts by byte and other scalar values by Python equality. For arrays and objects,
/// `insert` returns `Err(End::Catalog)` and `contains` returns `Err(End::Unhashable)`.
#[derive(Default)]
struct Values {
    texts: HashSet<Text>,
    others: Vec<Value>,
}

impl Values {
    fn insert(&mut self, value: &Value) -> Result<(), End> {
        match value {
            Value::String(s) => {
                self.texts.insert(s.clone());
            }
            Value::Array(_) | Value::Object(_) => return Err(End::Catalog),
            other => {
                if !self.others.iter().any(|v| same(v, other)) {
                    self.others.push(other.clone());
                }
            }
        }
        Ok(())
    }
    fn contains(&self, value: &Value) -> Result<bool, End> {
        match value {
            Value::String(s) => Ok(self.texts.contains(s)),
            Value::Array(_) | Value::Object(_) => Err(End::Unhashable),
            other => Ok(self.others.iter().any(|v| same(v, other))),
        }
    }
}

struct Record {
    id: Value,
    job: Value,
    module: Option<Value>,
    runs: Values,
}

pub struct Census {
    records: Vec<Record>,
    by_text: HashMap<Text, usize>,
    tests: Values,
}

fn member<'a>(value: &'a Value, key: &str) -> Result<&'a Value, End> {
    match value {
        Value::Object(o) => o.get(key).ok_or(End::Catalog),
        _ => Err(End::Catalog),
    }
}

fn inventory_tests(value: &Value, out: &mut Values) -> Result<(), End> {
    match value {
        Value::Object(object) => {
            for (key, inner) in object.iter() {
                match inner {
                    Value::Array(items) if key == &"tests" || key == &"controls" => {
                        for item in items {
                            let name = match item {
                                Value::Object(o) => o.get("test"),
                                other => Some(other),
                            };
                            if let Some(name @ Value::String(_)) = name {
                                out.insert(name)?;
                            }
                        }
                    }
                    _ => inventory_tests(inner, out)?,
                }
            }
        }
        Value::Array(items) => {
            for inner in items {
                inventory_tests(inner, out)?;
            }
        }
        _ => (),
    }
    Ok(())
}

impl Census {
    pub fn new(catalog: &Value, inventory: &Value) -> Result<Self, End> {
        let records = iterated(member(catalog, "records")?).ok_or(End::Catalog)?;
        let mut census = Census {
            records: Vec::new(),
            by_text: HashMap::new(),
            tests: Values::default(),
        };
        for record in records.iter() {
            let id = member(record, "id")?;
            let job = member(record, "job")?.clone();
            let module = member(record, "module").ok().cloned();
            if matches!(id, Value::Array(_) | Value::Object(_)) {
                return Err(End::Catalog);
            }
            let mut runs = Values::default();
            for test in iterated(member(record, "tests")?)
                .ok_or(End::Catalog)?
                .iter()
            {
                runs.insert(test)?;
            }
            for control in iterated(member(record, "controls")?)
                .ok_or(End::Catalog)?
                .iter()
            {
                runs.insert(member(control, "test")?)?;
            }
            match census.position(id) {
                Some(at) => {
                    let id = id.clone();
                    census.records[at] = Record {
                        id,
                        job,
                        module,
                        runs,
                    };
                }
                None => {
                    if let Value::String(text) = id {
                        census.by_text.insert(text.clone(), census.records.len());
                    }
                    let id = id.clone();
                    census.records.push(Record {
                        id,
                        job,
                        module,
                        runs,
                    });
                }
            }
        }
        inventory_tests(inventory, &mut census.tests)?;
        let mut joined = Vec::new();
        for Record { runs, .. } in &census.records {
            joined.extend(runs.texts.iter().cloned().map(Value::String));
            joined.extend(runs.others.iter().cloned());
        }
        for test in &joined {
            census.tests.insert(test)?;
        }
        Ok(census)
    }

    fn position(&self, id: &Value) -> Option<usize> {
        match id {
            Value::String(text) => self.by_text.get(text).copied(),
            _ => self.records.iter().position(|record| same(&record.id, id)),
        }
    }

    fn record(&self, check: &Value) -> Result<Option<&Record>, End> {
        if matches!(check, Value::Array(_) | Value::Object(_)) {
            return Err(End::Unhashable);
        }
        Ok(self.position(check).map(|at| &self.records[at]))
    }

    fn resolves(&self, check: &Value) -> Result<bool, End> {
        Ok(self.record(check)?.is_some() || self.tests.contains(check)?)
    }

    pub fn judge(
        &self,
        store: &mut Store,
        census: &Value,
        witness: &mut WitnessSource<'_>,
    ) -> Result<Judgment, End> {
        let mut judgment = Judgment::default();
        let surfaces = match census {
            Value::Object(o) => match o.get("surfaces") {
                Some(Value::Array(list)) => Some(list),
                _ => None,
            },
            _ => None,
        };
        let Some(surfaces) = surfaces else {
            judgment.refuse(
                "malformed-census",
                Value::Null,
                Text::from("the census needs a list of surfaces"),
            );
            return Ok(judgment);
        };
        let named: Vec<Value> = surfaces
            .iter()
            .map(|s| match s {
                Value::Object(o) => o.get("surface").cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            })
            .collect();
        for name in SURFACES {
            let value = Value::String(Text::from(name));
            if !named.iter().any(|n| same(n, &value)) {
                judgment.refuse(
                    "omitted-surface",
                    value,
                    Text::from("the census gives this surface no disposition"),
                );
            }
        }
        for (site, name) in surfaces.iter().zip(named) {
            let known = match &name {
                Value::String(s) if SURFACES.iter().any(|k| s == k) => Some(s.clone()),
                _ => None,
            };
            let Some(known) = known else {
                judgment.refuse(
                    "unknown-surface",
                    name,
                    text!(
                        "the census names a surface outside the ",
                        SURFACES.len(),
                        " in SURFACES"
                    ),
                );
                continue;
            };
            let Value::Object(site) = site else {
                unreachable!("a known surface name stands in an object")
            };
            if judgment.dispositions.iter().any(|(n, _)| n == &known) {
                judgment.refuse(
                    "duplicate-surface",
                    name,
                    Text::from("the surface has more than one disposition"),
                );
                continue;
            }
            let disposition = site.get("disposition").cloned().unwrap_or(Value::Null);
            judgment.dispositions.push((known.clone(), disposition));
            let mut out = Refusals::new();
            let reported = self
                .judge_site(store, site, &mut out, witness)
                .map_err(|end| End::Surface(known, Box::new(end)))?;
            for (code, reason) in out {
                judgment.refuse(code, name.clone(), reason);
            }
            if let Some(obligation) = reported {
                let mut entry = Object::new();
                entry.insert("surface", name.clone());
                for key in ["observation", "actor", "fault"] {
                    let value = obligation.get(key).cloned().expect("a reported member");
                    entry.insert(key, value);
                }
                judgment.reported.push(Value::Object(entry));
            }
        }
        let mut seen: Vec<(Text, Value)> = store.seen().map(|p| (str_of(&p), p)).collect();
        seen.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        for (shown, path) in seen {
            let Some(source) = store.load(&path)? else {
                continue;
            };
            let production = source.analysis.production().as_bytes();
            let lines: Vec<usize> = source
                .analysis
                .cut()
                .iter()
                .map(|&offset| production[..offset].iter().filter(|&&b| b == b'\n').count() + 1)
                .collect();
            for line in lines {
                judgment.refuse(
                    "cut-element",
                    Value::Null,
                    text!(
                        shown,
                        ":",
                        line,
                        ": a test-only element whose end is read more than one way; parenthesize its \
                         `<`, `>` or `|`, or move it into a test-only block or module"
                    ),
                );
            }
        }
        Ok(judgment)
    }

    fn judge_site(
        &self,
        store: &mut Store,
        site: &Object,
        out: &mut Refusals,
        witness: &mut WitnessSource<'_>,
    ) -> Result<Option<Object>, End> {
        let path = site.get("path").cloned().unwrap_or(Value::Null);
        if store.text(&path)?.is_none() {
            out.push((
                "missing-source",
                text!("path ", entry_repr(&path), " names no source file"),
            ));
            return Ok(None);
        }
        let operations: Vec<Text> = listed(site.get("operations"))?
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect();
        if operations.is_empty() {
            out.push((
                "missing-operation",
                Text::from("the surface names no atomic operation"),
            ));
        }
        for operation in &operations {
            let op = Value::String(operation.clone());
            if !store.holds(&path, &op, View::Scanned)? {
                out.push((
                    "missing-operation",
                    text!(str_of(&path), " holds no ", entry_repr(&op)),
                ));
            }
        }
        let writers: Vec<Object> = listed(site.get("writers"))?
            .into_iter()
            .filter_map(|v| match v {
                Value::Object(o) => Some(o),
                _ => None,
            })
            .collect();
        let writers: Vec<&Object> = writers.iter().collect();
        if writers.is_empty() {
            out.push(("missing-writer", Text::from("the surface names no writer")));
        }
        let apart = objects(site.get("apart")).into_iter();
        let apart = apart.flat_map(|entry| objects(entry.get("writers")));
        for writer in writers.iter().copied().chain(apart) {
            let place = writer.get("path").unwrap_or(&path).clone();
            let named = ["fn", "actor"]
                .iter()
                .all(|k| matches!(writer.get(k), Some(Value::String(s)) if !s.is_empty()));
            if !named {
                out.push((
                    "missing-writer",
                    Text::from("each writer needs a fn and an actor"),
                ));
                continue;
            }
            let evidence = writer.get("evidence").cloned().unwrap_or(Value::Null);
            if !store.holds(&place, &evidence, View::Production)? {
                out.push((
                    "unsupported-writer",
                    text!(
                        "writer ",
                        str_of(writer.get("fn").expect("a named writer")),
                        " cites ",
                        entry_repr(&evidence),
                        ", which ",
                        str_of(&place),
                        " does not hold"
                    ),
                ));
            }
        }
        if let Some(Value::Array(checks)) = site.get("checks") {
            for check in checks {
                if !self.resolves(check)? {
                    out.push((
                        "dangling-check",
                        text!(
                            str_of(check),
                            " is neither an obligation record nor an inventory test"
                        ),
                    ));
                }
            }
        }
        let is = |value: Option<&Value>, word: &str| matches!(value, Some(Value::String(s)) if s == &word);
        let count = site.get("writers_at_once");
        if !is(count, "one") && !is(count, "many") {
            out.push((
                "missing-thread-count",
                Text::from("writers_at_once must be one or many"),
            ));
        }
        let disposition = site.get("disposition");
        if is(count, "one") && !is(disposition, "serialized") {
            out.push((
                "inferred-thread-count",
                Text::from("one writer at a time holds only for a serialized surface"),
            ));
        }
        if !DISPOSITIONS.iter().any(|d| is(disposition, d)) {
            out.push((
                "unknown-disposition",
                text!(
                    "disposition ",
                    entry_repr(disposition.unwrap_or(&Value::Null)),
                    " is not one of ['covered', 'serialized', 'needs-kernel']"
                ),
            ));
        } else if is(disposition, "covered") {
            self.judge_covered(site, out, witness)?;
        } else if is(disposition, "serialized") {
            if !is(count, "one") {
                out.push((
                    "unserialized",
                    Text::from("a serialized surface admits one writer at a time"),
                ));
            }
            if !site.get("argument").is_some_and(truthy) {
                out.push((
                    "missing-argument",
                    Text::from("a serialized surface needs its writer and ownership argument"),
                ));
            }
            store.judge_serialized(site, &path, &operations, &writers, out)?;
        } else {
            let obligation = match site.get("obligation") {
                Some(Value::Object(o)) => Some(o),
                _ => None,
            };
            let whole = obligation.filter(|o| {
                ["observation", "actor", "fault"].iter().all(|k| {
                    matches!(o.get(k), Some(Value::String(s))
                        if s.to_str().is_none_or(|s| !crate::text::strip_str(s).is_empty()))
                })
            });
            match whole {
                Some(o) => return Ok(Some(o.clone())),
                None => out.push((
                    "missing-obligation",
                    Text::from("a needs-kernel surface names its observation, actor and fault"),
                )),
            }
        }
        Ok(None)
    }

    fn judge_covered(
        &self,
        site: &Object,
        out: &mut Refusals,
        witness: &mut WitnessSource<'_>,
    ) -> Result<(), End> {
        let checks = match site.get("checks") {
            Some(Value::Array(checks)) if !checks.is_empty() => checks,
            _ => {
                out.push((
                    "missing-check",
                    Text::from("a covered surface names its checks"),
                ));
                return Ok(());
            }
        };
        let kinds = ["fault", "state"];
        let found = match site.get("witness") {
            Some(Value::Object(w)) if matches!(w.get("kind"), Some(Value::String(k)) if kinds.iter().any(|x| k == x)) => {
                w
            }
            _ => {
                out.push((
                    "missing-witness",
                    Text::from("a covered surface needs a fault or state witness"),
                ));
                return Ok(());
            }
        };
        let check = found.get("check").cloned().unwrap_or(Value::Null);
        let test = found.get("test").cloned().unwrap_or(Value::Null);
        if !checks.iter().any(|c| same(c, &check)) {
            out.push((
                "irrelevant-witness",
                text!(
                    "the witness check ",
                    entry_repr(&check),
                    " is not among the surface's checks"
                ),
            ));
            return Ok(());
        }
        if !self.resolves(&check)? {
            return Ok(());
        }
        let record = self.record(&check)?;
        let body = match record {
            Some(record) if record.runs.contains(&test)? => {
                let (job, module) = (&record.job, record.module.as_ref());
                Some(witness(&test, Some(Lane { job, module }))?)
            }
            Some(_) => None,
            None if same(&test, &check) => Some(witness(&test, None)?),
            None => None,
        };
        let observes = found.get("observes");
        let body = match body {
            None => {
                out.push((
                    "irrelevant-witness",
                    text!(str_of(&check), " runs no test ", entry_repr(&test)),
                ));
                return Ok(());
            }
            Some(Witness::Unread) => {
                let job = record.map_or(Value::Null, |record| record.job.clone());
                out.push((
                    "irrelevant-witness",
                    text!(
                        str_of(&test),
                        " is a witness of the job ",
                        str_of(&job),
                        ", whose text this check does not read"
                    ),
                ));
                return Ok(());
            }
            Some(Witness::Text(body)) => body,
        };
        let asserted = match observes {
            Some(Value::String(o)) => o.to_str().is_some_and(|o| {
                !body.is_empty()
                    && flat(&body).contains(&flat(o))
                    && flat(&code(&body)).contains(&flat(&code(o)))
                    && whole_assertion(&code(o))
            }),
            _ => false,
        };
        if !asserted {
            out.push((
                "irrelevant-witness",
                text!(
                    str_of(&test),
                    " asserts no ",
                    entry_repr(observes.unwrap_or(&Value::Null))
                ),
            ));
            return Ok(());
        }
        let names = names(site)?;
        if !names.iter().any(|name| holds_word(&body, name)) {
            out.push((
                "irrelevant-witness",
                text!(
                    str_of(&test),
                    " names none of the surface's writers or operations"
                ),
            ));
        }
        Ok(())
    }
}

fn listed(value: Option<&Value>) -> Result<Vec<Value>, End> {
    match value {
        Some(v) if truthy(v) => Ok(iterated(v).ok_or(End::Listed)?.into_owned()),
        _ => Ok(Vec::new()),
    }
}

static OPERATION_NAME: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| compiled(&format!(r"\.{SPACE}*([a-z_]{WORD}{{3,}})")));

static ASSERTION: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| compiled(&format!(r"assert{WORD}*!{SPACE}*\(")));

fn names(site: &Object) -> Result<Vec<String>, End> {
    let mut names = Vec::new();
    let empty = Value::Array(Vec::new());
    let writers = iterated(site.get("writers").unwrap_or(&empty)).ok_or(End::Listed)?;
    for writer in writers.iter() {
        if let Value::Object(w) = writer
            && let Some(Value::String(f)) = w.get("fn")
        {
            let bytes = f.as_bytes();
            let last = bytes
                .windows(2)
                .rposition(|pair| pair == b"::")
                .map_or(bytes, |at| &bytes[at + 2..]);
            if let Ok(last) = std::str::from_utf8(last) {
                names.push(last.to_owned());
            }
        }
    }
    let operations = iterated(site.get("operations").unwrap_or(&empty)).ok_or(End::Listed)?;
    for operation in operations.iter() {
        let shown = str_of(operation);
        let shown = super::scan::unpaired(&shown);
        names.extend(
            OPERATION_NAME
                .captures_iter(&shown)
                .map(|c| c[1].to_owned()),
        );
    }
    names.retain(|n| !COMMON.contains(&n.as_str()));
    Ok(names)
}

fn holds_word(body: &str, name: &str) -> bool {
    let mut at = 0;
    while let Some(found) = body[at..].find(name).map(|n| at + n) {
        if boundary(body, found) && boundary(body, found + name.len()) {
            return true;
        }
        if found >= body.len() {
            return false;
        }
        at = super::scan::next_char(body, found);
    }
    false
}

fn whole_assertion(text: &str) -> bool {
    for found in bounded_iter(&ASSERTION, text) {
        let open = found.get_match().end() - 1;
        let mut depth = 0i64;
        for (i, c) in text[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => (),
            }
            if depth == 0 {
                if !crate::text::strip_str(&text[open + 1..open + i]).is_empty() {
                    return true;
                }
                break;
            }
        }
    }
    false
}

#[derive(Default)]
pub struct Judgment {
    pub refusals: Vec<Value>,
    pub dispositions: Vec<(Text, Value)>,
    pub reported: Vec<Value>,
}

impl Judgment {
    fn refuse(&mut self, code: &str, surface: Value, reason: Text) {
        let mut entry = Object::new();
        entry.insert("code", Value::String(Text::from(code)));
        entry.insert("surface", surface);
        entry.insert("reason", Value::String(reason));
        self.refusals.push(Value::Object(entry));
    }
}
