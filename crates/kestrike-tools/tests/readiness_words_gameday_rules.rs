//! The hand cases read the committed catalog, runbooks and record, and take every word they compare
//! from a hand row of `tables/gameday-rules.json`.

#![cfg(target_os = "linux")]

use std::collections::BTreeSet;

use kestrike_tools::gameday::CATALOG;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::readiness;
use kestrike_tools::text;

use crate::readiness_words::{Table, document, hand, hand_rows, table};

const SHAPE: &str =
    "the_committed_catalog_holds_gd_1_to_gd_14_each_with_mode_oracle_guardrail_and_restoration";
const ABANDON: &str =
    "a_committed_package_whose_abort_sends_abandon_names_each_blocked_capability_the_abort_uses";
const STORE: &str = "the_committed_store_outage_drill_reads_a_refused_bump_outside_the_report_and_names_a_held_restarts_ends";
const READS: &str = "a_committed_package_whose_runbooks_use_a_blocked_read_names_the_read_tools";
const FIRE: &str =
    "the_committed_fire_drill_links_only_the_revision_of_an_entry_a_met_rehearsal_verified";

const HAND: [(&str, &str); 21] = [
    (SHAPE, "host stops"),
    (SHAPE, "guards"),
    (SHAPE, "automatic"),
    (SHAPE, "budgets"),
    (ABANDON, "abort"),
    (ABANDON, "sends"),
    (ABANDON, "wave"),
    (ABANDON, "capabilities"),
    (STORE, "id"),
    (STORE, "denied prefix"),
    (STORE, "denied"),
    (READS, "blocked"),
    (READS, "read tools"),
    (READS, "exempt"),
    (READS, "unmarked"),
    (READS, "link"),
    (READS, "spellings"),
    (FIRE, "id"),
    (FIRE, "draft"),
    (FIRE, "or"),
    (FIRE, "met"),
];

fn rules() -> Table {
    table("gameday-rules").unwrap_or_else(|refused| panic!("{}", refused.join("\n")))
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

fn word<'a>(rules: &'a Table, case: &str, label: &str) -> Result<&'a str, String> {
    text_in(hand(rules, case, label)?, &format!("the hand row {label}"))
}

fn words<'a>(rules: &'a Table, case: &str, label: &str) -> Result<Vec<&'a str>, String> {
    texts_in(hand(rules, case, label)?, &format!("the hand row {label}"))
}

fn parsed(path: &str) -> Result<Value, String> {
    let text = document(path).map_err(|error| format!("{path}: {error}"))?;
    json::parse_unique(&text).map_err(|error| format!("{path}: {error}"))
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
}

fn packages(catalog: &Value) -> Result<Vec<Package<'_>>, String> {
    let entries = object_in(catalog, "the catalog")?
        .get("entries")
        .ok_or("the catalog holds no entries")?;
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
    let path = ["prerequisites"];
    let held = list_in(package.get(&path)?, &package.named(&path))?.len();
    if u64::try_from(held).ok() == Some(*count) {
        Ok(())
    } else {
        Err(format!(
            "{}: {held} prerequisites, where {count} are counted",
            package.id
        ))
    }
}

fn shape(rules: &Table) -> Result<(), String> {
    let stops = words(rules, SHAPE, "host stops")?;
    if readiness::HOST_STOPS[..] != stops[..] {
        return Err(format!(
            "HOST_STOPS {:?} differs from {stops:?}",
            readiness::HOST_STOPS
        ));
    }
    let guards = words(rules, SHAPE, "guards")?;
    let automatic = word(rules, SHAPE, "automatic")?;
    let catalog = parsed(CATALOG)?;
    for package in packages(&catalog)? {
        let id = package.id;
        for path in [
            &["oracle", "reach"][..],
            &["oracle", "expected"],
            &["guardrail"],
        ] {
            let filled = match package.get(path)? {
                Value::String(text) => !text.is_empty(),
                Value::Array(items) => !items.is_empty(),
                _ => false,
            };
            if !filled {
                return Err(format!(
                    "{}: no text or list that is not empty",
                    package.named(path)
                ));
            }
        }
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
        for clause in list_in(
            package.get(&["hypothesis"])?,
            &package.named(&["hypothesis"]),
        )? {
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
    let top = object_in(&catalog, "the catalog")?;
    if !top.get("run_rule").is_some_and(readiness::filled) {
        return Err("the catalog's run_rule is not filled".to_owned());
    }
    let budgets = top.get("budgets").ok_or("the catalog holds no budgets")?;
    let mut units = Vec::new();
    for (name, budget) in object_in(budgets, "the catalog's budgets")?.iter() {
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
    let expected = list_in(hand(rules, SHAPE, "budgets")?, "the hand row budgets")?
        .iter()
        .map(|pair| texts_in(pair, "a pair of the hand row budgets"))
        .collect::<Result<Vec<_>, _>>()?;
    if units == expected {
        Ok(())
    } else {
        Err(format!("the budgets and their units are {units:?}"))
    }
}

fn abandon(rules: &Table) -> Result<(), String> {
    let abort = word(rules, ABANDON, "abort")?;
    let sends = word(rules, ABANDON, "sends")?;
    let wave = format!("{}{}", word(rules, ABANDON, "wave")?, readiness::TBD);
    let capabilities = words(rules, ABANDON, "capabilities")?;
    let ending = format!(": {}", readiness::TBD);
    let catalog = parsed(CATALOG)?;
    for package in packages(&catalog)? {
        let id = package.id;
        let steps = package.text(&["restoration", "steps"])?;
        let after = steps.split_once(abort).map_or("", |(_, after)| after);
        if !after.contains(sends) {
            continue;
        }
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
    Ok(())
}

fn store(rules: &Table) -> Result<(), String> {
    let id = word(rules, STORE, "id")?;
    let prefix = word(rules, STORE, "denied prefix")?;
    let denied = format!("{}{}", word(rules, STORE, "denied")?, readiness::TBD);
    let catalog = parsed(CATALOG)?;
    let packages = packages(&catalog)?;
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

fn fire(rules: &Table) -> Result<(), String> {
    let id = word(rules, FIRE, "id")?;
    let draft = word(rules, FIRE, "draft")?;
    let joiner = word(rules, FIRE, "or")?;
    let met = word(rules, FIRE, "met")?;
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
    let catalog = parsed(CATALOG)?;
    counted(package(&packages(&catalog)?, id)?)
}

/// `owed` reads each runbook's text from `runbooks`, so the unmarked copy and each respelling read the
/// text that `reads` read once from the file.
#[derive(Clone)]
struct Walk<'a> {
    id: &'a str,
    runbooks: Vec<(String, String)>,
    prerequisites: Vec<&'a str>,
}

fn owed<'a>(
    walks: &[Walk<'a>],
    blocked: &BTreeSet<String>,
    read_tools: &str,
    spelled: &dyn Fn(&str) -> String,
) -> Result<Vec<&'a str>, String> {
    let mut found = Vec::new();
    for walk in walks {
        let mut links = BTreeSet::new();
        for (file, text) in &walk.runbooks {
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
    let (mut found, mut from) = (Vec::new(), 0);
    for (line, &start) in starts.iter().enumerate() {
        let Some(rest) = text[start..].strip_prefix("### ") else {
            continue;
        };
        let Some((title, _)) = rest.split_once('\n') else {
            continue;
        };
        if start < from || title.is_empty() {
            continue;
        }
        let body = starts[line + 1];
        let end = starts[line + 1..]
            .iter()
            .copied()
            .find(|&at| text[at..].starts_with('#'))
            .unwrap_or(text.len());
        found.push((title, &text[body..end]));
        from = end;
    }
    found
}

fn anchor(title: &str) -> String {
    let kept: String = title
        .to_lowercase()
        .chars()
        .filter(|each| matches!(each, 'a'..='z' | '0'..='9' | ' ' | '-'))
        .collect();
    kept.split(' ')
        .filter(|each| !each.is_empty())
        .collect::<Vec<_>>()
        .join("-")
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

/// `respelled` replaces `opens`, an anchor of one or more of `a-z`, `0-9` and `-`, and `closes` with
/// `into.0`, the anchor and `into.1`.
fn respelled(text: &str, (opens, closes): (&str, &str), into: (&str, &str)) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(opens) {
        let after = &rest[at + opens.len()..];
        let run = after
            .bytes()
            .take_while(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
            .count();
        if run > 0 && after[run..].starts_with(closes) {
            out.push_str(&rest[..at]);
            out.push_str(into.0);
            out.push_str(&after[..run]);
            out.push_str(into.1);
            rest = &after[run + closes.len()..];
        } else {
            let step = at + rest[at..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&rest[..step]);
            rest = &rest[step..];
        }
    }
    out.push_str(rest);
    out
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

fn reads(rules: &Table) -> Result<(), String> {
    let readme =
        document(readiness::README).map_err(|error| format!("{}: {error}", readiness::README))?;
    let blocked = blocked_anchors(&readme);
    let named: BTreeSet<String> = words(rules, READS, "blocked")?
        .into_iter()
        .map(str::to_owned)
        .collect();
    if blocked != named {
        return Err(format!("the blocked sections are {blocked:?}"));
    }
    let read_tools = word(rules, READS, "read tools")?;
    let mut exempt = words(rules, READS, "exempt")?;
    exempt.sort_unstable();
    let unmarked_id = word(rules, READS, "unmarked")?;
    let [opens, closes] = words(rules, READS, "link")?[..] else {
        return Err("the hand row link holds no two texts".to_owned());
    };
    let index = parsed(&format!("{}index.json", readiness::RUNBOOKS))?;
    let index_entries = object_in(&index, "the runbook index")?
        .get("entries")
        .ok_or("the runbook index holds no entries")?;
    let mut files = std::collections::BTreeMap::new();
    for entry in list_in(index_entries, "the runbook index's entries")? {
        let entry = object_in(entry, "an entry of the runbook index")?;
        let member = |key: &str| {
            let value = entry
                .get(key)
                .ok_or_else(|| format!("an index entry has no {key}"))?;
            text_in(value, &format!("the {key} of an index entry"))
        };
        files.insert(member("id")?, member("file")?);
    }
    let catalog = parsed(CATALOG)?;
    let mut walks = Vec::new();
    for package in packages(&catalog)? {
        let mut runbooks = Vec::new();
        for slug in package.texts(&["runbooks"])? {
            let file = files
                .get(slug)
                .ok_or_else(|| format!("{}: the runbook {slug} has no index entry", package.id))?;
            let text =
                document(file).map_err(|error| format!("{}: {file}: {error}", package.id))?;
            runbooks.push(((*file).to_owned(), text));
        }
        walks.push(Walk {
            id: package.id,
            runbooks,
            prerequisites: package.texts(&["prerequisites"])?,
        });
    }
    let plain = |text: &str| text.to_owned();
    same(
        &owed(&walks, &blocked, read_tools, &plain)?,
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
        &owed(&unmarked, &blocked, read_tools, &plain)?,
        &owing,
        "the unmarked catalog",
    )?;
    for spelling in list_in(hand(rules, READS, "spellings")?, "the hand row spellings")? {
        let [label, into_opens, into_closes] = texts_in(spelling, "a spelling")?[..] else {
            return Err("a spelling holds no three texts".to_owned());
        };
        let spelled = |text: &str| respelled(text, (opens, closes), (into_opens, into_closes));
        same(
            &owed(&unmarked, &blocked, read_tools, &spelled)?,
            &owing,
            label,
        )?;
        same(
            &owed(&walks, &blocked, read_tools, &spelled)?,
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
    assert_eq!(hand_rows(&rules()), HAND);
}

#[test]
fn the_section_walk_ends_a_section_at_a_line_that_opens_with_a_hash() {
    let marker = readiness::TBD.replace(" - ", "\n  -\n  ");
    let text = format!(
        "intro\n### Reading A Host's Report (v2)\nsteps {marker}\n## Other\n### Plain\nnothing\n"
    );
    let body = format!("steps {marker}\n");
    assert_eq!(
        sections(&text),
        [
            ("Reading A Host's Report (v2)", body.as_str()),
            ("Plain", "nothing\n")
        ]
    );
    assert_eq!(
        blocked_anchors(&text),
        BTreeSet::from(["reading-a-hosts-report-v2".to_owned()])
    );
}

#[test]
fn the_link_spelling_rewrites_each_link_whose_anchor_is_a_run_of_slug_characters() {
    let text = "[a](README.md#a-1) [b](README.md#) [c](README.md#B) [d](README.md#d)";
    assert_eq!(
        respelled(text, ("(README.md#", ")"), ("(<README.md#", ">)")),
        "[a](<README.md#a-1>) [b](README.md#) [c](README.md#B) [d](<README.md#d>)"
    );
}
