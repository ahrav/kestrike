//! A case fails and reports the path if an input file is missing or contains invalid UTF-8, or if the
//! catalog or index contains invalid JSON or a repeated key.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::readiness::{self, RUNBOOKS};
use kestrike_tools::text::Text;

use super::scans::{
    Found, PART_WORDS, Read, STORE_ALARM, WARM_UP_FLAG, cells_of, equals, guides, journal_unread,
    linked_files, linked_path, member, names_guide, part_unnamed, read_or_refuse, still_counts,
    unheld, unrouted, warm_up_guarded, word,
};
use crate::readiness_words::{
    Region, Table, cut, document, hand, hand_rows, table, table_lines, top,
};

pub(super) const ALARMS: &str = "crates/kestrike/src/failover/report/alarms.json";
pub(super) const JOURNAL: &str =
    "each_committed_guide_reads_the_journal_first_for_a_row_on_the_reconcilers_store_alarm";
pub(super) const SEALED: &str =
    "each_committed_guide_reads_a_sealed_status_field_first_at_its_part_path";
const ROUTED: &str =
    "the_committed_guides_route_each_paging_alarm_to_the_procedures_its_decision_row_links";
const SENT: &str =
    "a_committed_store_runbook_lists_each_alarm_a_guide_sends_to_it_and_covers_its_log_steps";

pub(super) type Case = fn(&Read) -> Result<(), String>;

pub(super) const OVER_THE_INDEX: [(&str, Case); 6] = [
    ("routed_rows", routed_rows),
    ("counter_rows", counter_rows),
    ("journal_first", journal_first),
    ("warm_up_hold", warm_up_hold),
    ("part_reads", part_reads),
    ("paging_procedures", paging_procedures),
];

pub(super) const STORE_RUNBOOK: (&str, Case) = ("store_runbook", store_runbook);

fn over_the_tree(case: Case) {
    case(&document).unwrap_or_else(|failure| panic!("{failure}"));
}

pub(super) fn index_path() -> String {
    format!("{RUNBOOKS}index.json")
}

fn read_json(read: &Read, path: &str) -> Result<Value, String> {
    let text = read_or_refuse(read, path)?;
    json::parse_unique(&text).map_err(|error| format!("{path}: no JSON: {error}"))
}

pub(super) fn inputs(read: &Read) -> Result<(Value, Value), String> {
    Ok((read_json(read, ALARMS)?, read_json(read, &index_path())?))
}

pub(super) fn lists<'a>(
    catalog: &'a Value,
    index: &'a Value,
) -> Result<(&'a [Value], &'a [Value]), String> {
    let entries = list(index, "entries", &index_path())?;
    Ok((list(catalog, "rows", ALARMS)?, entries))
}

pub(super) fn list<'a>(value: &'a Value, key: &str, path: &str) -> Result<&'a [Value], String> {
    match member(value, key) {
        Ok(Value::Array(items)) => Ok(items),
        _ => Err(format!("{path}: the member {key:?} is absent or no list")),
    }
}

fn text_of(value: &Value) -> Result<&str, String> {
    match value {
        Value::String(text) => text
            .to_str()
            .ok_or_else(|| format!("{} is no UTF-8", json::line(value))),
        _ => Err(format!("{} is no text", json::line(value))),
    }
}

pub(super) fn routing() -> Result<Table, String> {
    table("routing").map_err(|refused| refused.join("\n"))
}

pub(super) fn ids(words: &Value) -> Result<BTreeSet<String>, String> {
    let Value::Array(items) = words else {
        return Err(format!(
            "the hand row's words {} are no list",
            json::line(words)
        ));
    };
    if items.is_empty() {
        return Err("the hand row's words are an empty list".to_owned());
    }
    items
        .iter()
        .map(|item| text_of(item).map(str::to_owned))
        .collect()
}

fn none_found(scan: &str, found: Found) {
    assert_eq!(found, Found::new(), "{scan} finds rows");
}

/// `shared` gives the id of each entry of another kind than `investigation` whose file is a value of
/// `guides`.
pub(super) fn shared<'a>(
    entries: &'a [Value],
    guides: &HashMap<String, String>,
) -> Result<Vec<&'a str>, String> {
    let files: HashSet<&str> = guides.values().map(String::as_str).collect();
    let mut shared = Vec::new();
    for entry in entries {
        if !equals(entry, "kind", "investigation")? && files.contains(word(entry, "file")?) {
            shared.push(word(entry, "id")?);
        }
    }
    Ok(shared)
}

pub(super) fn routed_rows(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let (rows, entries) = lists(&catalog, &index)?;
    none_found("unrouted", unrouted(rows, entries, read)?);
    let mut routes = HashMap::new();
    for route in list(&catalog, "routes", ALARMS)? {
        let route = text_of(route)?;
        routes.insert(
            format!("RB-route-{route}"),
            format!("{RUNBOOKS}RB-route-{route}.md"),
        );
    }
    let guides = guides(entries)?;
    let unfiled = guides.iter().filter(|(_, file)| file.is_none());
    if let Some(id) = unfiled.map(|(id, _)| *id).min() {
        return Err(format!("{}: the guide {id} names no file", index_path()));
    }
    let indexed: HashMap<String, String> = guides
        .iter()
        .filter_map(|(id, file)| Some(((*id).to_owned(), (*file)?.to_owned())))
        .collect();
    assert_eq!(indexed, routes);
    let shared = shared(entries, &routes)?;
    if !shared.is_empty() {
        return Err(format!(
            "{}: the entries {shared:?} of another kind name a guide's file",
            index_path()
        ));
    }
    let mut paged = false;
    for row in rows {
        if equals(row, "severity", "page")? && names_guide(&guides, row)? {
            paged = true;
            break;
        }
    }
    assert!(paged, "no paging row names a guide");
    Ok(())
}

fn counter_rows(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let (rows, entries) = lists(&catalog, &index)?;
    none_found("still_counts", still_counts(rows, entries, read)?);
    let guides = guides(entries)?;
    let mut counted = false;
    for row in rows {
        if equals(member(row, "condition")?, "op", "delta")? && names_guide(&guides, row)? {
            counted = true;
            break;
        }
    }
    assert!(counted, "no row on a rise of a count names a guide");
    Ok(())
}

pub(super) fn journal_judged(
    rows: &[Value],
    entries: &[Value],
) -> Result<BTreeSet<String>, String> {
    let guides = guides(entries)?;
    let mut judged = BTreeSet::new();
    for row in rows {
        if equals(row, "signal", STORE_ALARM)? && names_guide(&guides, row)? {
            judged.insert(word(row, "id")?.to_owned());
        }
    }
    Ok(judged)
}

fn journal_first(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let (rows, entries) = lists(&catalog, &index)?;
    none_found("journal_unread", journal_unread(rows, entries, read)?);
    let judged = journal_judged(rows, entries)?;
    let routing = routing()?;
    let asked = ids(hand(&routing, JOURNAL, "judged")?)?;
    assert!(
        asked.is_subset(&judged),
        "{asked:?} lies outside {judged:?}"
    );
    Ok(())
}

fn warm_up_hold(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let (rows, entries) = lists(&catalog, &index)?;
    none_found("unheld", unheld(rows, entries, read)?);
    let guides = guides(entries)?;
    let mut guarded = false;
    for row in rows {
        if names_guide(&guides, row)? && warm_up_guarded(row)? {
            guarded = true;
            break;
        }
    }
    assert!(guarded, "no row of a guide guards on {WARM_UP_FLAG}");
    Ok(())
}

pub(super) fn part_judged(
    rows: &[Value],
    entries: &[Value],
    read: &Read,
) -> Result<BTreeSet<String>, String> {
    let unnamed = |path: &str| read(path).map(|text| text.replace(PART_WORDS, "`"));
    Ok(part_unnamed(rows, entries, &unnamed)?
        .into_iter()
        .map(|(alarm, _)| alarm)
        .collect())
}

fn part_reads(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let (rows, entries) = lists(&catalog, &index)?;
    none_found("part_unnamed", part_unnamed(rows, entries, read)?);
    let judged = part_judged(rows, entries, read)?;
    let routing = routing()?;
    let asked = ids(hand(&routing, SEALED, "judged")?)?;
    assert!(
        asked.is_subset(&judged),
        "{asked:?} lies outside {judged:?}"
    );
    let unjudged = hand(&routing, SEALED, "unjudged")?;
    if !matches!(unjudged, Value::Array(items) if items.len() == 1) {
        return Err(format!(
            "the hand row unjudged holds {}, which is no list of one id",
            json::line(unjudged)
        ));
    }
    let unasked = ids(unjudged)?;
    assert!(unasked.is_disjoint(&judged), "{unasked:?} meets {judged:?}");
    Ok(())
}

pub(super) fn paging_procedures(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let entries = list(&index, "entries", &index_path())?;
    let mut by_id = HashMap::new();
    let mut files = BTreeSet::new();
    for entry in entries {
        by_id.insert(word(entry, "id")?, entry);
        if equals(entry, "kind", "procedure")? {
            files.insert(word(entry, "file")?.to_owned());
        }
    }
    let named: Vec<Text> = files.iter().map(|file| Text::from(file.as_str())).collect();
    let mut pairs = BTreeSet::new();
    for row in list(&catalog, "rows", ALARMS)? {
        let slug = word(row, "runbook")?;
        let Some(guide) = by_id.get(slug) else {
            return Err(format!(
                "row {}: runbook {slug} has no index entry",
                word(row, "id")?
            ));
        };
        if !equals(row, "severity", "page")? || !equals(guide, "kind", "investigation")? {
            continue;
        }
        let (id, file) = (word(row, "id")?, word(guide, "file")?);
        let text = read_or_refuse(read, file)?;
        let line = table_lines(&text)
            .into_iter()
            .find(|(alarm, _)| alarm == id)
            .map(|(_, line)| line)
            .ok_or_else(|| format!("row {id}: {file} holds no decision table line for it"))?;
        let cells = cells_of(line);
        let procedure = cells
            .get(4)
            .ok_or_else(|| format!("row {id}: {file} holds {} cells", cells.len()))?;
        let linked: BTreeSet<String> = linked_files(procedure, file)
            .intersection(&files)
            .cloned()
            .collect();
        let routed = readiness::routed(&text, &Text::from(id), &named)
            .map_err(|refusal| format!("row {id}: routed refuses {file}: {refusal:?}"))?;
        let expected: BTreeSet<Text> = linked
            .iter()
            .map(|file| Text::from(file.as_str()))
            .collect();
        assert_eq!(routed, expected, "{id}");
        pairs.extend(linked.into_iter().map(|file| (id.to_owned(), file)));
    }
    let routing = routing()?;
    let counts = hand(&routing, ROUTED, "counts")?;
    let alarms: BTreeSet<&String> = pairs.iter().map(|(alarm, _)| alarm).collect();
    assert_eq!(
        (member(counts, "alarms")?, member(counts, "pairs")?),
        (
            &Value::Integer(Integer::from(alarms.len())),
            &Value::Integer(Integer::from(pairs.len()))
        )
    );
    Ok(())
}

pub(super) fn route_guides(names: Vec<OsString>) -> Result<Vec<String>, String> {
    let mut guides = Vec::new();
    for name in names {
        let bytes = name.as_bytes();
        if bytes.starts_with(b"RB-route-") && bytes.ends_with(b".md") {
            guides.push(
                name.into_string()
                    .map_err(|name| format!("{RUNBOOKS}{}: no UTF-8 name", name.display()))?,
            );
        }
    }
    guides.sort_unstable();
    Ok(guides)
}

pub(super) fn sent_to(text: &str, runbook: &str, path: &str) -> Result<BTreeSet<String>, String> {
    let target = linked_path(runbook, path);
    let mut sent = BTreeSet::new();
    for (alarm, line) in table_lines(text) {
        let cells = cells_of(line);
        let procedure = cells
            .get(4)
            .ok_or_else(|| format!("{path}: the line of {alarm} holds no fifth cell"))?;
        if linked_files(procedure, path).contains(&target) {
            sent.insert(alarm);
        }
    }
    Ok(sent)
}

fn store_runbook(read: &Read) -> Result<(), String> {
    let routing = routing()?;
    let words = hand(&routing, SENT, "sent")?;
    let runbook = word(words, "runbook")?;
    let directory = top().join(RUNBOOKS);
    let mut names = Vec::new();
    for entry in fs::read_dir(&directory)
        .map_err(|error| format!("{RUNBOOKS}: the directory does not list: {error}"))?
    {
        names.push(
            entry
                .map_err(|error| format!("{RUNBOOKS}: an entry does not list: {error}"))?
                .file_name(),
        );
    }
    let mut sent = BTreeSet::new();
    for guide in &route_guides(names)? {
        let path = format!("{RUNBOOKS}{guide}");
        sent.extend(sent_to(&read_or_refuse(read, &path)?, runbook, &path)?);
    }
    let asked = ids(member(words, "ids")?)?;
    assert!(asked.is_subset(&sent), "{asked:?} lies outside {sent:?}");
    let path = format!("{RUNBOOKS}{runbook}");
    let text = read_or_refuse(read, &path)?;
    let mut row = Object::new();
    row.insert("row", member(words, "row")?.clone());
    let points = match cut(&text, &Value::Array(vec![Value::Object(row)])) {
        Ok(Region::Text(points)) => points,
        other => return Err(format!("{path}: {other:?}")),
    };
    for alarm in &sent {
        assert!(points.contains(&format!("`{alarm}`")), "{alarm}");
    }
    Ok(())
}

#[test]
fn every_committed_alarm_row_is_routed_and_every_paging_row_reaches_a_procedure() {
    over_the_tree(routed_rows);
}

#[test]
fn each_committed_guide_names_its_counter_rows_in_the_deviation_of_step_g1() {
    over_the_tree(counter_rows);
}

#[test]
fn each_committed_guide_reads_the_journal_first_for_a_row_on_the_reconcilers_store_alarm() {
    over_the_tree(journal_first);
}

#[test]
fn each_committed_guide_says_what_a_row_under_the_warm_up_hold_does_on_this_tree_and_names_the_hold()
 {
    over_the_tree(warm_up_hold);
}

#[test]
fn each_committed_guide_reads_a_sealed_status_field_first_at_its_part_path() {
    over_the_tree(part_reads);
}

#[test]
fn the_committed_guides_route_each_paging_alarm_to_the_procedures_its_decision_row_links() {
    over_the_tree(paging_procedures);
}

#[test]
fn a_committed_store_runbook_lists_each_alarm_a_guide_sends_to_it_and_covers_its_log_steps() {
    over_the_tree(store_runbook);
}

#[test]
fn the_cases_over_the_tree_read_every_hand_row_of_the_routing_table() {
    let routing = routing().unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(
        hand_rows(&routing),
        [
            (JOURNAL, "judged"),
            (SEALED, "judged"),
            (SEALED, "unjudged"),
            (ROUTED, "counts"),
            (SENT, "sent"),
        ]
    );
}
