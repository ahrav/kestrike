//! A case fails and reports the path if an input file is missing or contains invalid UTF-8, or if the
//! catalog or index contains invalid JSON or a repeated key.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::readiness::{self, RUNBOOKS};
use kestrike_tools::text::Text;

use super::scans::{
    Found, Read, SEALED_WORDS, STORE_ALARM, WARM_UP_FLAG, cells_of, equals, guides, journal_unread,
    linked_files, member, sealed_unmarked, still_counts, unheld, unrouted, word,
};
use crate::readiness_words::{
    Region, Table, cut, document, hand, hand_rows, links, table, table_lines, top,
};

pub(super) const ALARMS: &str = "crates/kestrike/src/failover/report/alarms.json";
pub(super) const JOURNAL: &str =
    "each_committed_guide_reads_the_journal_first_for_a_row_on_the_reconcilers_store_alarm";
pub(super) const SEALED: &str =
    "each_committed_guide_marks_a_first_read_of_a_sealed_status_field_blocked";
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
    ("sealed_reads", sealed_reads),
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
    let text = read(path).map_err(|reason| format!("{path}: {reason}"))?;
    json::parse_unique(&text).map_err(|error| format!("{path}: no JSON: {error}"))
}

pub(super) fn inputs(read: &Read) -> Result<(Value, Value), String> {
    Ok((read_json(read, ALARMS)?, read_json(read, &index_path())?))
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
    items
        .iter()
        .map(|item| text_of(item).map(str::to_owned))
        .collect()
}

fn routed_to_a_guide(row: &Value, guides: &HashMap<&str, &str>) -> Result<bool, String> {
    Ok(match member(row, "runbook")? {
        Value::String(slug) => slug.to_str().is_some_and(|slug| guides.contains_key(slug)),
        _ => false,
    })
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

fn routed_rows(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let rows = list(&catalog, "rows", ALARMS)?;
    let entries = list(&index, "entries", &index_path())?;
    none_found("unrouted", unrouted(rows, entries, read)?);
    let mut routes = HashMap::new();
    for route in list(&catalog, "routes", ALARMS)? {
        let route = text_of(route)?;
        routes.insert(
            format!("RB-route-{route}"),
            format!("{RUNBOOKS}RB-route-{route}.md"),
        );
    }
    let indexed: HashMap<String, String> = guides(entries)?
        .into_iter()
        .map(|(id, file)| (id.to_owned(), file.to_owned()))
        .collect();
    assert_eq!(indexed, routes);
    assert_eq!(shared(entries, &routes)?, Vec::<&str>::new());
    let by_route: HashMap<&str, &str> = routes
        .iter()
        .map(|(id, file)| (id.as_str(), file.as_str()))
        .collect();
    let mut paged = false;
    for row in rows {
        if equals(row, "severity", "page")? && routed_to_a_guide(row, &by_route)? {
            paged = true;
            break;
        }
    }
    assert!(paged, "no paging row names a guide");
    Ok(())
}

fn counter_rows(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let rows = list(&catalog, "rows", ALARMS)?;
    let entries = list(&index, "entries", &index_path())?;
    none_found("still_counts", still_counts(rows, entries, read)?);
    let guides = guides(entries)?;
    let mut counted = false;
    for row in rows {
        if equals(member(row, "condition")?, "op", "delta")? && routed_to_a_guide(row, &guides)? {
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
        if equals(row, "signal", STORE_ALARM)? && routed_to_a_guide(row, &guides)? {
            judged.insert(word(row, "id")?.to_owned());
        }
    }
    Ok(judged)
}

fn journal_first(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let rows = list(&catalog, "rows", ALARMS)?;
    let entries = list(&index, "entries", &index_path())?;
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
    let rows = list(&catalog, "rows", ALARMS)?;
    let entries = list(&index, "entries", &index_path())?;
    none_found("unheld", unheld(rows, entries, read)?);
    let guides = guides(entries)?;
    let mut guarded = false;
    'rows: for row in rows {
        if !routed_to_a_guide(row, &guides)? {
            continue;
        }
        let Value::Array(guards) = member(row, "guard")? else {
            return Err(format!("the guard of {} is no list", json::line(row)));
        };
        for guard in guards {
            if equals(guard, "field", WARM_UP_FLAG)? {
                guarded = true;
                break 'rows;
            }
        }
    }
    assert!(guarded, "no row of a guide guards on {WARM_UP_FLAG}");
    Ok(())
}

pub(super) fn sealed_judged(
    rows: &[Value],
    entries: &[Value],
    read: &Read,
) -> Result<BTreeSet<String>, String> {
    let unsealed = |path: &str| read(path).map(|text| text.replace(SEALED_WORDS, ""));
    Ok(sealed_unmarked(rows, entries, &unsealed)?
        .into_iter()
        .map(|(alarm, _)| alarm)
        .collect())
}

fn sealed_reads(read: &Read) -> Result<(), String> {
    let (catalog, index) = inputs(read)?;
    let rows = list(&catalog, "rows", ALARMS)?;
    let entries = list(&index, "entries", &index_path())?;
    none_found("sealed_unmarked", sealed_unmarked(rows, entries, read)?);
    let judged = sealed_judged(rows, entries, read)?;
    let routing = routing()?;
    let asked = ids(hand(&routing, SEALED, "judged")?)?;
    assert!(
        asked.is_subset(&judged),
        "{asked:?} lies outside {judged:?}"
    );
    let unasked = ids(hand(&routing, SEALED, "unjudged")?)?;
    assert!(unasked.is_disjoint(&judged), "{unasked:?} meets {judged:?}");
    Ok(())
}

fn paging_procedures(read: &Read) -> Result<(), String> {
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
        let (id, slug) = (word(row, "id")?, word(row, "runbook")?);
        let guide = by_id
            .get(slug)
            .ok_or_else(|| format!("row {id}: runbook {slug} has no index entry"))?;
        if !equals(row, "severity", "page")? || !equals(guide, "kind", "investigation")? {
            continue;
        }
        let file = word(guide, "file")?;
        let text = read(file).map_err(|reason| format!("{file}: {reason}"))?;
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
        let mut routed = BTreeSet::new();
        for found in readiness::routed(&text, &Text::from(id), &named)
            .map_err(|refusal| format!("row {id}: routed refuses {file}: {refusal:?}"))?
        {
            let found = found
                .to_str()
                .ok_or_else(|| format!("row {id}: routed gives {}", found.repr()))?;
            routed.insert(found.to_owned());
        }
        assert_eq!(routed, linked, "{id}");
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

fn store_runbook(read: &Read) -> Result<(), String> {
    let routing = routing()?;
    let words = hand(&routing, SENT, "sent")?;
    let runbook = word(words, "runbook")?;
    let directory = top().join(RUNBOOKS);
    let listing = fs::read_dir(&directory)
        .map_err(|error| format!("{RUNBOOKS}: the directory does not list: {error}"))?;
    let mut guides = Vec::new();
    for entry in listing {
        let name = entry
            .map_err(|error| format!("{RUNBOOKS}: an entry does not list: {error}"))?
            .file_name()
            .into_string()
            .map_err(|name| format!("{RUNBOOKS}{}: no UTF-8 name", name.display()))?;
        if name.starts_with("RB-route-") && name.ends_with(".md") {
            guides.push(name);
        }
    }
    guides.sort_unstable();
    let mut sent = BTreeSet::new();
    for guide in &guides {
        let path = format!("{RUNBOOKS}{guide}");
        let text = read(&path).map_err(|reason| format!("{path}: {reason}"))?;
        for (alarm, line) in table_lines(&text) {
            let piece = line
                .split('|')
                .nth(5)
                .ok_or_else(|| format!("{path}: the line of {alarm} holds no sixth piece"))?;
            if links(piece).iter().any(|(file, _)| file == runbook) {
                sent.insert(alarm);
            }
        }
    }
    let asked = ids(member(words, "ids")?)?;
    assert!(asked.is_subset(&sent), "{asked:?} lies outside {sent:?}");
    let path = format!("{RUNBOOKS}{runbook}");
    let text = read(&path).map_err(|reason| format!("{path}: {reason}"))?;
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
fn each_committed_guide_marks_a_first_read_of_a_sealed_status_field_blocked() {
    over_the_tree(sealed_reads);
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
