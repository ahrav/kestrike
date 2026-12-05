//! The hand cases read the committed catalog through the reader's `member` cut, and the runbook
//! README, the runbook index, the runbooks it names and the readiness record through `document`;
//! the words they compare come from hand rows of `tables/gameday-rules.json` and from constants of
//! `kestrike_tools::readiness`.

#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use kestrike_tools::gameday::CATALOG;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::readiness;
use kestrike_tools::text::{self, Text};
use regex::{Captures, Regex};

use crate::readiness_words::{Region, Table, cut, document, hand, hand_rows, source, table};

const SHAPE: &str =
    "the_committed_catalog_holds_gd_1_to_gd_14_each_with_mode_oracle_guardrail_and_restoration";
const ABANDON: &str =
    "a_committed_package_whose_abort_sends_abandon_names_each_blocked_capability_the_abort_uses";
const STORE: &str = "the_committed_store_outage_drill_reads_a_refused_bump_outside_the_report_and_names_a_held_restarts_ends";
const READS: &str = "a_committed_package_whose_runbooks_use_a_blocked_read_names_the_read_tools";
const FIRE: &str =
    "the_committed_fire_drill_links_only_the_revision_of_an_entry_a_met_rehearsal_verified";

/// `Rules::hand` adds each `(case, label)` it reads to `read`, so the hand-rows case compares the
/// pairs the cases read with `hand_rows` of `table`.
struct Rules {
    table: Table,
    read: RefCell<BTreeSet<(String, String)>>,
}

impl Rules {
    fn hand(&self, case: &str, label: &str) -> Result<&Value, String> {
        self.read
            .borrow_mut()
            .insert((case.to_owned(), label.to_owned()));
        hand(&self.table, case, label)
    }

    fn word(&self, case: &str, label: &str) -> Result<&str, String> {
        text_in(self.hand(case, label)?, &format!("the hand row {label}"))
    }

    fn words(&self, case: &str, label: &str) -> Result<Vec<&str>, String> {
        texts_in(self.hand(case, label)?, &format!("the hand row {label}"))
    }

    fn distinct(&self, case: &str, label: &str) -> Result<Vec<&str>, String> {
        let words = self.words(case, label)?;
        let seen: BTreeSet<&str> = words.iter().copied().collect();
        if words.is_empty() || seen.len() != words.len() || seen.contains("") {
            return Err(format!(
                "the hand row {label} holds no distinct texts that are not empty"
            ));
        }
        Ok(words)
    }
}

fn rules() -> Rules {
    Rules {
        table: table("gameday-rules").unwrap_or_else(|refused| panic!("{}", refused.join("\n"))),
        read: RefCell::default(),
    }
}

fn text_in<'a>(value: &'a Value, what: &str) -> Result<&'a str, String> {
    match value {
        Value::String(text) => text
            .to_str()
            .ok_or_else(|| format!("{what} holds a lone surrogate")),
        _ => Err(format!("{what} is no text")),
    }
}

fn list_in<'a>(value: &'a Value, what: &str) -> Result<&'a [Value], String> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(format!("{what} is no list")),
    }
}

fn texts_in<'a>(value: &'a Value, what: &str) -> Result<Vec<&'a str>, String> {
    list_in(value, what)?
        .iter()
        .map(|item| text_in(item, what))
        .collect()
}

fn object_in<'a>(value: &'a Value, what: &str) -> Result<&'a Object, String> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(format!("{what} is no object")),
    }
}

fn parsed(path: &str) -> Result<Value, String> {
    let text = document(path).map_err(|error| format!("{path}: {error}"))?;
    json::parse_unique(&text).map_err(|error| format!("{path}: {error}"))
}

fn member(path: &[&str]) -> Result<Value, String> {
    let text = document(CATALOG).map_err(|error| format!("{CATALOG}: {error}"))?;
    let steps = path.iter().map(|step| Value::String(Text::from(*step)));
    let mut step = Object::new();
    step.insert("member", Value::Array(steps.collect()));
    match cut(&text, &Value::Array(vec![Value::Object(step)])) {
        Ok(Region::Value(value)) => Ok(value),
        Ok(Region::Text(text)) => Ok(Value::String(Text::from(text.as_str()))),
        Err(error) => Err(format!("{CATALOG}: {error}")),
    }
}

/// `Package::get` names the package's `id` in the error of a read that fails.
struct Package<'a> {
    id: &'a str,
    members: &'a Object,
}

impl<'a> Package<'a> {
    fn named(&self, path: &[&str]) -> String {
        format!("{}: {}", self.id, path.join("."))
    }

    fn get(&self, path: &[&str]) -> Result<&'a Value, String> {
        let absent = || format!("{}: the member is absent", self.named(path));
        let (first, rest) = path.split_first().ok_or_else(absent)?;
        let mut value = self.members.get(first).ok_or_else(absent)?;
        for key in rest {
            value = match value {
                Value::Object(object) => object.get(key),
                _ => None,
            }
            .ok_or_else(absent)?;
        }
        Ok(value)
    }

    fn text(&self, path: &[&str]) -> Result<&'a str, String> {
        text_in(self.get(path)?, &self.named(path))
    }

    fn texts(&self, path: &[&str]) -> Result<Vec<&'a str>, String> {
        texts_in(self.get(path)?, &self.named(path))
    }

    fn list(&self, path: &[&str]) -> Result<&'a [Value], String> {
        list_in(self.get(path)?, &self.named(path))
    }
}

fn packages(entries: &Value) -> Result<Vec<Package<'_>>, String> {
    list_in(entries, "the catalog's entries")?
        .iter()
        .enumerate()
        .map(|(at, entry)| {
            let members = object_in(entry, &format!("entry {at}"))?;
            let id = members
                .get("id")
                .ok_or_else(|| format!("entry {at} has no id"))?;
            Ok(Package {
                id: text_in(id, &format!("the id of entry {at}"))?,
                members,
            })
        })
        .collect()
}

fn package<'p, 'a>(packages: &'p [Package<'a>], id: &str) -> Result<&'p Package<'a>, String> {
    packages
        .iter()
        .find(|package| package.id == id)
        .ok_or_else(|| format!("{id}: the id of the hand rows is no package"))
}

fn counted(package: &Package) -> Result<(), String> {
    let (_, count) = readiness::GAMEDAY_PREREQUISITES
        .iter()
        .find(|(id, _)| *id == package.id)
        .ok_or_else(|| format!("{}: no count of prerequisites", package.id))?;
    let held = package.list(&["prerequisites"])?.len();
    if u64::try_from(held).ok() == Some(*count) {
        Ok(())
    } else {
        Err(format!(
            "{}: {held} prerequisites, where {count} are counted",
            package.id
        ))
    }
}

/// Requires a filled text at `oracle.reach`, `oracle.expected` and `restoration.steps`, and distinct
/// filled texts at `guardrail`.
fn stated(package: &Package) -> Result<(), String> {
    for path in [
        &["oracle", "reach"][..],
        &["oracle", "expected"],
        &["restoration", "steps"],
    ] {
        if !readiness::filled(package.get(path)?) {
            return Err(format!("{}: no filled text", package.named(path)));
        }
    }
    let guardrail = &["guardrail"];
    if readiness::distinct_texts(package.get(guardrail)?) {
        Ok(())
    } else {
        Err(format!(
            "{}: no distinct filled texts",
            package.named(guardrail)
        ))
    }
}

/// Requires the `id`s of the record's `items` to be distinct filled texts.
fn distinct_ids(record: &Value) -> Result<(), String> {
    let items = object_in(record, "the record")?
        .get("items")
        .ok_or("the record holds no items")?;
    let ids = list_in(items, "the record's items")?
        .iter()
        .enumerate()
        .map(|(at, item)| {
            let id = object_in(item, &format!("item {at}"))?.get("id");
            id.cloned().ok_or_else(|| format!("item {at} has no id"))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if readiness::distinct_texts(&Value::Array(ids)) {
        Ok(())
    } else {
        Err("the record's item ids are no distinct filled texts".to_owned())
    }
}

fn shape(rules: &Rules) -> Result<(), String> {
    let stops = rules.words(SHAPE, "host stops")?;
    if readiness::HOST_STOPS[..] != stops[..] {
        return Err(format!(
            "HOST_STOPS {:?} differs from {stops:?}",
            readiness::HOST_STOPS
        ));
    }
    let guards = rules.distinct(SHAPE, "guards")?;
    let automatic = rules.word(SHAPE, "automatic")?;
    if !readiness::RESTORATIONS.contains(&automatic) {
        return Err(format!(
            "the hand row automatic {automatic:?} is no RESTORATIONS name"
        ));
    }
    let entries = member(&["entries"])?;
    let packages = packages(&entries)?;
    for id in &stops {
        package(&packages, id)?;
    }
    for package in &packages {
        let id = package.id;
        package.text(&["mode"])?;
        stated(package)?;
        let class = package.text(&["restoration", "class"])?;
        if !readiness::RESTORATIONS.contains(&class) {
            return Err(format!(
                "{id}: the restoration class {class:?} is no RESTORATIONS name"
            ));
        }
        if stops.contains(&id) {
            let guardrail = package.texts(&["guardrail"])?;
            if let Some(guard) = guards.iter().find(|guard| !guardrail.contains(guard)) {
                return Err(format!("{id}: the guardrail lacks {guard:?}"));
            }
            if class == automatic {
                return Err(format!(
                    "{id}: a package that stops hosts restores {class:?}"
                ));
            }
        }
        let mut claimed = BTreeSet::new();
        for clause in package.list(&["hypothesis"])? {
            let items = object_in(clause, &package.named(&["hypothesis"]))?
                .get("items")
                .ok_or_else(|| format!("{id}: a hypothesis clause has no items"))?;
            claimed.extend(texts_in(items, &package.named(&["hypothesis", "items"]))?);
        }
        let items: BTreeSet<&str> = package.texts(&["items"])?.into_iter().collect();
        if claimed != items {
            return Err(format!(
                "{id}: the clauses grade {claimed:?} and the items are {items:?}"
            ));
        }
        let prerequisites = package.texts(&["prerequisites"])?;
        if !prerequisites
            .iter()
            .any(|each| each.contains(readiness::TBD))
        {
            return Err(format!("{id}: no prerequisite holds {:?}", readiness::TBD));
        }
    }
    if !readiness::filled(&member(&["run_rule"])?) {
        return Err("the catalog's run_rule is not filled".to_owned());
    }
    distinct_ids(&parsed(readiness::RECORD)?)?;
    let budgets = member(&["budgets"])?;
    let mut units = Vec::new();
    for (name, budget) in object_in(&budgets, "the catalog's budgets")?.iter() {
        let name = name
            .to_str()
            .ok_or("a budget's name holds a lone surrogate")?;
        let budget = object_in(budget, &format!("the budget {name}"))?;
        let unit = budget
            .get("unit")
            .ok_or_else(|| format!("the budget {name} has no unit"))?;
        units.push(vec![name, text_in(unit, &format!("the unit of {name}"))?]);
        if budget.get("value") != Some(&Value::Null) {
            return Err(format!("the budget {name} holds a value other than null"));
        }
    }
    let expected = list_in(rules.hand(SHAPE, "budgets")?, "the hand row budgets")?
        .iter()
        .map(|pair| texts_in(pair, "a pair of the hand row budgets"))
        .collect::<Result<Vec<_>, _>>()?;
    if units == expected {
        Ok(())
    } else {
        Err(format!("the budgets and their units are {units:?}"))
    }
}

fn abandon(rules: &Rules) -> Result<(), String> {
    let abort = rules.word(ABANDON, "abort")?;
    let sends = rules.word(ABANDON, "sends")?;
    let wave = format!("{}{}", rules.word(ABANDON, "wave")?, readiness::TBD);
    let capabilities = rules.distinct(ABANDON, "capabilities")?;
    let ending = format!("{}{}", rules.word(ABANDON, "ending")?, readiness::TBD);
    let entries = member(&["entries"])?;
    let mut abandoning = Vec::new();
    for package in packages(&entries)? {
        let id = package.id;
        let steps = package.text(&["restoration", "steps"])?;
        let after = steps.split_once(abort).map_or("", |(_, after)| after);
        if !after.contains(sends) {
            continue;
        }
        abandoning.push(id);
        let prerequisites = package.texts(&["prerequisites"])?;
        let blocked: Vec<&str> = prerequisites
            .into_iter()
            .filter(|each| each.ends_with(&ending))
            .collect();
        if !blocked.contains(&wave.as_str()) {
            return Err(format!(
                "{id}: no blocked prerequisite is the wave values' text"
            ));
        }
        for capability in &capabilities {
            let held = blocked
                .iter()
                .filter(|each| each.contains(capability))
                .count();
            if held != 1 {
                return Err(format!(
                    "{id}: {held} blocked prerequisites hold {capability:?}"
                ));
            }
        }
    }
    let named = rules.words(ABANDON, "abandoning")?;
    if abandoning != named {
        return Err(format!(
            "the packages whose abort sends {sends:?} are {abandoning:?}"
        ));
    }
    Ok(())
}

fn store(rules: &Rules) -> Result<(), String> {
    let id = rules.word(STORE, "id")?;
    let prefix = rules.word(STORE, "denied prefix")?;
    let denied = format!("{}{}", rules.word(STORE, "denied")?, readiness::TBD);
    let entries = member(&["entries"])?;
    let packages = packages(&entries)?;
    let drill = package(&packages, id)?;
    let prerequisites = drill.texts(&["prerequisites"])?;
    let held: Vec<&str> = prerequisites
        .into_iter()
        .filter(|each| each.starts_with(prefix))
        .collect();
    if held != [denied.as_str()] {
        return Err(format!(
            "{id}: the prerequisites that start with {prefix:?} are {held:?}"
        ));
    }
    counted(drill)
}

fn fire(rules: &Rules) -> Result<(), String> {
    let id = rules.word(FIRE, "id")?;
    let draft = rules.word(FIRE, "draft")?;
    let joiner = rules.word(FIRE, "or")?;
    let met = rules.word(FIRE, "met")?;
    let names: Vec<&str> = readiness::VERIFIED.iter().map(|(name, _)| *name).collect();
    let statuses: Vec<&str> = readiness::STATUSES
        .into_iter()
        .filter(|status| *status != draft)
        .collect();
    if names != statuses {
        return Err(format!(
            "VERIFIED names {names:?}, the statuses past {draft} are {statuses:?}"
        ));
    }
    if names.join(joiner) != met {
        return Err(format!("VERIFIED joined is {:?}", names.join(joiner)));
    }
    let entries = member(&["entries"])?;
    let packages = packages(&entries)?;
    let drill = package(&packages, id)?;
    let prerequisites = drill.texts(&["prerequisites"])?;
    let last = prerequisites.last().copied().unwrap_or_default();
    if !last.contains(met) || !last.ends_with(readiness::TBD) {
        return Err(format!(
            "{id}: the last prerequisite {last:?} lacks {met:?} or the marker"
        ));
    }
    if !drill.text(&["oracle", "expected"])?.contains(met) {
        return Err(format!("{id}: oracle.expected lacks {met:?}"));
    }
    counted(drill)
}

/// `owed` uses `runbooks` as keys into `texts`, so the unmarked copy and each respelling share one
/// read of each file.
#[derive(Clone)]
struct Walk<'a> {
    id: &'a str,
    runbooks: Vec<&'a str>,
    prerequisites: Vec<&'a str>,
}

fn owed<'a>(
    walks: &[Walk<'a>],
    texts: &BTreeMap<&str, String>,
    blocked: &BTreeSet<String>,
    read_tools: &str,
    spelled: &dyn Fn(&str) -> String,
) -> Result<Vec<&'a str>, String> {
    let mut found = Vec::new();
    for walk in walks {
        let mut links = BTreeSet::new();
        for file in &walk.runbooks {
            let text = texts
                .get(file)
                .ok_or_else(|| format!("{}: {file}: the text was not read", walk.id))?;
            let cited = readiness::cited_anchors(&spelled(text))
                .map_err(|refusal| format!("{}: {file}: {refusal}", walk.id))?;
            links.extend(cited);
        }
        let marked = walk
            .prerequisites
            .iter()
            .any(|each| each.starts_with(read_tools) && each.contains(readiness::TBD));
        if !links.is_disjoint(blocked) && !marked {
            found.push(walk.id);
        }
    }
    Ok(found)
}

/// `sections` returns the title and body of each newline-terminated `### ` heading with a nonempty
/// title, the body ending ahead of the first later line that opens with `#`, or at the end of `text`.
fn sections(text: &str) -> Vec<(&str, &str)> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let mut found = Vec::new();
    for (line, &start) in starts.iter().enumerate() {
        let Some(rest) = text[start..].strip_prefix("### ") else {
            continue;
        };
        let Some((title, _)) = rest.split_once('\n') else {
            continue;
        };
        if title.is_empty() {
            continue;
        }
        let body = starts[line + 1];
        let end = starts[line + 1..]
            .iter()
            .copied()
            .find(|&at| text[at..].starts_with('#'))
            .unwrap_or(text.len());
        found.push((title, &text[body..end]));
    }
    found
}

fn anchor(title: &str) -> String {
    let kept: String = title
        .to_lowercase()
        .chars()
        .filter(|each| matches!(each, 'a'..='z' | '0'..='9' | ' ' | '-'))
        .collect();
    text::words(&kept).collect::<Vec<_>>().join("-")
}

fn blocked_anchors(readme: &str) -> BTreeSet<String> {
    sections(readme)
        .into_iter()
        .filter(|(_, body)| {
            text::words(body)
                .collect::<Vec<_>>()
                .join(" ")
                .contains(readiness::TBD)
        })
        .map(|(title, _)| anchor(title))
        .collect()
}

fn link((opens, closes): (&str, &str)) -> Result<Regex, String> {
    let pattern = format!(
        "{}([a-z0-9-]+){}",
        regex::escape(opens),
        regex::escape(closes)
    );
    Regex::new(&pattern).map_err(|error| format!("the hand row link: {error}"))
}

fn respelled(text: &str, link: &Regex, (opens, closes): (&str, &str)) -> String {
    link.replace_all(text, |found: &Captures| {
        format!("{opens}{}{closes}", &found[1])
    })
    .into_owned()
}

fn same(found: &[&str], expected: &[&str], what: &str) -> Result<(), String> {
    if found == expected {
        Ok(())
    } else {
        Err(format!(
            "{what}: the owing packages are {found:?}, where {expected:?} are named"
        ))
    }
}

type Files<'a> = BTreeMap<&'a str, Result<&'a str, String>>;

/// Returns the `file` of each `id`, where the last entry of an id decides, and in the index's
/// order one fault for each `id` or `file` that is absent or is no text, the `id` first.
fn listed(index: &Value) -> Result<(Files<'_>, Vec<String>), String> {
    let entries = object_in(index, "the runbook index")?
        .get("entries")
        .ok_or("the runbook index holds no entries")?;
    let (mut files, mut faults) = (Files::new(), Vec::new());
    let entries = list_in(entries, "the runbook index's entries")?;
    for (at, entry) in entries.iter().enumerate() {
        let entry = object_in(entry, &format!("index entry {at}"))?;
        let field = |key: &str| match entry.get(key) {
            Some(value) => text_in(value, &format!("the {key} of index entry {at}")),
            None => Err(format!("index entry {at} has no {key}")),
        };
        let file = field("file");
        match field("id") {
            Ok(id) => {
                files.insert(id, file.clone());
            }
            Err(error) => faults.push(error),
        }
        faults.extend(file.err());
    }
    Ok((files, faults))
}

fn reads(rules: &Rules) -> Result<(), String> {
    let readme =
        document(readiness::README).map_err(|error| format!("{}: {error}", readiness::README))?;
    let blocked = blocked_anchors(&readme);
    let named: BTreeSet<String> = rules
        .words(READS, "blocked")?
        .into_iter()
        .map(str::to_owned)
        .collect();
    if blocked != named {
        return Err(format!("the blocked sections are {blocked:?}"));
    }
    let read_tools = rules.word(READS, "read tools")?;
    let mut exempt = rules.words(READS, "exempt")?;
    exempt.sort_unstable();
    let unmarked_id = rules.word(READS, "unmarked")?;
    let [opens, closes] = rules.words(READS, "link")?[..] else {
        return Err("the hand row link holds no two texts".to_owned());
    };
    let link = link((opens, closes))?;
    let index = parsed(&format!("{}index.json", readiness::RUNBOOKS))?;
    let (files, faults) = listed(&index)?;
    let entries = member(&["entries"])?;
    let (mut walks, mut texts) = (Vec::new(), BTreeMap::new());
    for package in packages(&entries)? {
        let mut runbooks = Vec::new();
        for slug in package.texts(&["runbooks"])? {
            let file = match files.get(slug) {
                Some(Ok(file)) => *file,
                Some(Err(error)) => return Err(format!("{}: {slug}: {error}", package.id)),
                None => {
                    return Err(format!(
                        "{}: the runbook {slug} has no index entry",
                        package.id
                    ));
                }
            };
            if !texts.contains_key(file) {
                let text =
                    source(file).map_err(|error| format!("{}: {file}: {error}", package.id))?;
                texts.insert(file, text);
            }
            runbooks.push(file);
        }
        walks.push(Walk {
            id: package.id,
            runbooks,
            prerequisites: package.texts(&["prerequisites"])?,
        });
    }
    if let Some(error) = faults.first() {
        return Err(format!("the runbook index: {error}"));
    }
    let plain = |text: &str| text.to_owned();
    same(
        &owed(&walks, &texts, &blocked, read_tools, &plain)?,
        &exempt,
        "the catalog",
    )?;
    let mut unmarked = walks.clone();
    let handoff = unmarked
        .iter_mut()
        .find(|walk| walk.id == unmarked_id)
        .ok_or_else(|| format!("{unmarked_id}: the id of the hand rows is no package"))?;
    let at = handoff
        .prerequisites
        .iter()
        .position(|each| each.starts_with(read_tools))
        .ok_or_else(|| {
            format!("{unmarked_id}: no prerequisite starts with the read tools' text")
        })?;
    handoff.prerequisites[at] = read_tools;
    let owing: Vec<&str> = std::iter::once(unmarked_id)
        .chain(exempt.iter().copied())
        .collect();
    same(
        &owed(&unmarked, &texts, &blocked, read_tools, &plain)?,
        &owing,
        "the unmarked catalog",
    )?;
    let spellings = list_in(rules.hand(READS, "spellings")?, "the hand row spellings")?;
    if spellings.is_empty() {
        return Err("the hand row spellings holds no spelling".to_owned());
    }
    for spelling in spellings {
        let [label, into_opens, into_closes] = texts_in(spelling, "a spelling")?[..] else {
            return Err("a spelling holds no three texts".to_owned());
        };
        let spelled = |text: &str| respelled(text, &link, (into_opens, into_closes));
        same(
            &owed(&unmarked, &texts, &blocked, read_tools, &spelled)?,
            &owing,
            label,
        )?;
        same(
            &owed(&walks, &texts, &blocked, read_tools, &spelled)?,
            &exempt,
            label,
        )?;
    }
    Ok(())
}

#[test]
fn the_committed_catalog_holds_gd_1_to_gd_14_each_with_mode_oracle_guardrail_and_restoration() {
    assert_eq!(shape(&rules()), Ok(()));
}

#[test]
fn a_committed_package_whose_abort_sends_abandon_names_each_blocked_capability_the_abort_uses() {
    assert_eq!(abandon(&rules()), Ok(()));
}

#[test]
fn the_committed_store_outage_drill_reads_a_refused_bump_outside_the_report_and_names_a_held_restarts_ends()
 {
    assert_eq!(store(&rules()), Ok(()));
}

#[test]
fn a_committed_package_whose_runbooks_use_a_blocked_read_names_the_read_tools() {
    assert_eq!(reads(&rules()), Ok(()));
}

#[test]
fn the_committed_fire_drill_links_only_the_revision_of_an_entry_a_met_rehearsal_verified() {
    assert_eq!(fire(&rules()), Ok(()));
}

#[test]
fn the_hand_rows_the_cases_read_are_the_hand_rows_of_the_table() {
    let rules = rules();
    let ran = [
        shape(&rules),
        abandon(&rules),
        store(&rules),
        reads(&rules),
        fire(&rules),
    ];
    assert!(ran.iter().all(Result::is_ok), "{ran:?}");
    let rows: BTreeSet<(String, String)> = hand_rows(&rules.table)
        .into_iter()
        .map(|(case, label)| (case.to_owned(), label.to_owned()))
        .collect();
    assert_eq!(*rules.read.borrow(), rows);
}

#[test]
fn a_blank_reach_expected_guard_or_steps_fails_the_package_by_its_id() {
    let entries = member(&["entries"]).expect("the catalog's entries are read");
    let checked = |entries: &Value| {
        let packages = packages(entries).expect("each entry is an object with a text id");
        let id = packages.last().expect("the catalog holds a package").id;
        (id.to_owned(), packages.iter().try_for_each(stated))
    };
    let (id, unchanged) = checked(&entries);
    assert_eq!(unchanged, Ok(()));
    for (path, fault) in [
        (&["oracle", "reach"][..], "no filled text"),
        (&["oracle", "expected"], "no filled text"),
        (&["restoration", "steps"], "no filled text"),
        (&["guardrail"], "no distinct filled texts"),
    ] {
        let mut changed = entries.clone();
        let Value::Array(list) = &mut changed else {
            panic!("the catalog's entries are a list");
        };
        let mut at = list.last_mut();
        for key in path {
            at = match at {
                Some(Value::Object(object)) => object.get_mut(key),
                _ => None,
            };
        }
        let blank = Value::String(Text::from(" "));
        match at.expect("the last package holds the member") {
            Value::Array(guards) => guards[0] = blank,
            text => *text = blank,
        }
        let named = format!("{id}: {}: {fault}", path.join("."));
        assert_eq!(checked(&changed), (id.clone(), Err(named)));
    }
}

#[test]
fn record_item_ids_fail_where_one_is_blank_absent_or_repeated() {
    let checked = |items: &str| {
        let text = format!(r#"{{"items": [{items}]}}"#);
        distinct_ids(&json::parse_unique(&text).expect("the record text parses"))
    };
    let fault = Err("the record's item ids are no distinct filled texts".to_owned());
    assert_eq!(checked(r#"{"id": "a"}, {"id": "b"}"#), Ok(()));
    assert_eq!(checked(r#"{"id": "a"}, {"id": " "}"#), fault);
    assert_eq!(checked(r#"{"id": "a"}, {"id": "a"}"#), fault);
    assert_eq!(
        checked(r#"{"id": "a"}, {}"#),
        Err("item 1 has no id".to_owned())
    );
}

#[test]
fn the_section_walk_ends_a_section_at_a_line_that_opens_with_a_hash() {
    let marker = readiness::TBD.replace(" - ", "\n  -\n  ");
    let tbd = readiness::TBD;
    let text = format!(
        "intro\n### Reading A Host's  Re-port (v2)\nsteps {marker}\n#tag {tbd}\n### Empty\n## Other\n\
         ### \nx {tbd}\n### Plain\nnothing\n### Last"
    );
    let body = format!("steps {marker}\n");
    assert_eq!(
        sections(&text),
        [
            ("Reading A Host's  Re-port (v2)", body.as_str()),
            ("Empty", ""),
            ("Plain", "nothing\n")
        ]
    );
    assert_eq!(
        blocked_anchors(&text),
        BTreeSet::from(["reading-a-hosts-re-port-v2".to_owned()])
    );
    let tail = format!("### Tail\nends {marker}");
    let ends = format!("ends {marker}");
    assert_eq!(sections(&tail), [("Tail", ends.as_str())]);
    assert_eq!(blocked_anchors(&tail), BTreeSet::from(["tail".to_owned()]));
}

#[test]
fn an_index_entry_with_no_file_is_a_fault_whatever_entry_of_its_id_follows() {
    let read = |text: &str| {
        let index = json::parse_unique(text).expect("the index text parses");
        let (files, faults) = listed(&index).expect("the index holds a list of objects");
        let file = files.get("RB-a").cloned();
        (file.map(|file| file.map(str::to_owned)), faults)
    };
    assert_eq!(
        read(r#"{"entries": [{"id": "RB-a"}, {"id": "RB-a", "file": "a.md"}]}"#),
        (
            Some(Ok("a.md".to_owned())),
            vec!["index entry 0 has no file".to_owned()]
        )
    );
    assert_eq!(
        read(r#"{"entries": [{"id": "RB-a", "file": "b.md"}, {"id": "RB-a", "file": "a.md"}]}"#),
        (Some(Ok("a.md".to_owned())), Vec::new())
    );
}

#[test]
fn the_link_spelling_rewrites_each_link_whose_anchor_is_a_run_of_slug_characters() {
    let text = "[a](README.md#a-1) [b](README.md#) [c](README.md#B) [d](README.md#d) \
                [e](README.md#a b) [f](README.md#a_b) [g](README.md#e \"t\")";
    let link = link(("(README.md#", ")")).expect("the pattern compiles");
    assert_eq!(
        respelled(text, &link, ("(<README.md#", ">)")),
        "[a](<README.md#a-1>) [b](README.md#) [c](README.md#B) [d](<README.md#d>) \
         [e](README.md#a b) [f](README.md#a_b) [g](README.md#e \"t\")"
    );
}
