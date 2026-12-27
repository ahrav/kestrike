//! The planted cases run each routing scan over guide texts, rows and index entries they write, and
//! compare every finding with the one recorded for that text.

use std::cell::RefCell;
use std::collections::HashMap;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::readiness::{RUNBOOKS, TBD};
use kestrike_tools::text::Text;

use super::planted_cells::PLANTED_CELLS;
use super::scans::{
    Found, STORE_ALARM, WARM_UP_FLAG, cells_of, journal_unread, part_unnamed, still_counts, unheld,
    unrouted,
};
use crate::readiness_words::{sentences, table_lines};

pub(super) fn text(word: &str) -> Value {
    Value::String(Text::from(word))
}

pub(super) fn object(members: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

pub(super) fn entry(id: &str, file: &str, kind: &str) -> Value {
    object(vec![
        ("id", text(id)),
        ("file", text(file)),
        ("kind", text(kind)),
    ])
}

pub(super) fn found(pairs: &[(&str, &str)]) -> Found {
    pairs
        .iter()
        .map(|(alarm, why)| ((*alarm).to_owned(), (*why).to_owned()))
        .collect()
}

fn scanned(result: Result<Found, String>) -> Found {
    result.unwrap_or_else(|refusal| panic!("the scan refuses: {refusal}"))
}

fn page(text: &str) -> impl Fn(&str) -> Result<String, String> + '_ {
    move |_| Ok(text.to_owned())
}

#[test]
fn a_guide_whose_step_g1_deviation_omits_a_counter_row_is_reported() {
    let guide = format!("{RUNBOOKS}RB-route-telemetry.md");
    let entries = [
        entry("RB-route-telemetry", &guide, "investigation"),
        entry(
            "RB-attach-slots",
            &format!("{RUNBOOKS}RB-attach-slots.md"),
            "procedure",
        ),
    ];
    let rows: Vec<Value> = [
        ("report-forged", "RB-route-telemetry", "delta"),
        ("host-silent", "RB-route-telemetry", "positive"),
        ("attach-failed", "RB-attach-slots", "delta"),
    ]
    .into_iter()
    .map(|(alarm, slug, op)| {
        object(vec![
            ("id", text(alarm)),
            ("runbook", text(slug)),
            ("condition", object(vec![("op", text(op))])),
        ])
    })
    .collect();
    let steps = |deviation: &str, evidence: &str, next: &str| {
        format!(
            "### Step G1: Read\n\n- **Effect:** READ-ONLY\n- **Deviation:** {deviation}\n- **Evidence:** \
             {evidence}\n\n### Step G2: Open\n\n- **Deviation:** {next}\n"
        )
    };
    let named = "the condition ended.\n  `report-forged`: a still count does not end it.";
    let text = steps(named, "the field", "none");
    assert_eq!(
        scanned(still_counts(&rows, &entries, &page(&text))),
        Found::new()
    );
    for text in [
        steps("the condition ended.", "`report-forged`", "none"),
        steps("the condition ended.", "the field", "`report-forged`"),
        steps("`report-forgeds`", "the field", "none"),
        "### Step G1: Read\n\n- **Evidence:** the field\n\n### Step G2: Open\n\n- **Deviation:** \
         `report-forged`\n"
            .to_owned(),
        "`report-forged`\n".to_owned(),
    ] {
        assert_eq!(
            scanned(still_counts(&rows, &entries, &page(&text))),
            found(&[("report-forged", &guide)]),
            "{text}"
        );
    }
}

#[test]
fn a_guide_whose_row_on_the_reconcilers_store_alarm_reads_the_status_first_is_reported() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let entries = [
        entry("RB-route-store", &guide, "investigation"),
        entry(
            "RB-store-degraded",
            &format!("{RUNBOOKS}RB-store-degraded.md"),
            "procedure",
        ),
    ];
    let rows: Vec<Value> = [
        (
            "store-instance-change-reconciler",
            "RB-route-store",
            STORE_ALARM,
        ),
        (
            "store-instance-change",
            "RB-route-store",
            "entries.watermark",
        ),
        (
            "store-unknown-rate-reconciler",
            "RB-store-degraded",
            STORE_ALARM,
        ),
    ]
    .into_iter()
    .map(|(alarm, slug, signal)| {
        object(vec![
            ("id", text(alarm)),
            ("runbook", text(slug)),
            ("signal", text(signal)),
        ])
    })
    .collect();
    let line = |alarm: &str, first: &str| {
        format!(
            "| `{alarm}` | page | x | {first} | [RB-store-degraded](RB-store-degraded.md#store-restore) |\n"
        )
    };
    let host = line("store-instance-change", "`entries.watermark`");
    let journal = "the journal's last `ClientWithdrawn` line, then `store_alarm`";
    let named = line("store-instance-change-reconciler", journal);
    let text = format!("{named}{host}");
    assert_eq!(
        scanned(journal_unread(&rows, &entries, &page(&text))),
        Found::new()
    );
    for text in [
        line("store-instance-change-reconciler", "`store_alarm`"),
        line(
            "store-instance-change-reconciler",
            "`store_alarm`, then the journal's last `ClientWithdrawn` line",
        ),
        line(
            "store-instance-change-reconciler",
            "`status.json`, whose `store_alarm` the journal's last `ClientWithdrawn` line confirms",
        ),
        named
            .replace("| x |", &format!("| {journal} |"))
            .replace(&format!("| {journal} | ["), "| `store_alarm` | ["),
        String::new(),
        format!("| `store-instance-change-reconciler` | page | {journal} |\n"),
    ] {
        let text = format!("{text}{host}");
        assert_eq!(
            scanned(journal_unread(&rows, &entries, &page(&text))),
            found(&[("store-instance-change-reconciler", &guide)]),
            "{text}"
        );
    }
}

#[test]
fn a_guide_that_leaves_a_row_under_the_warm_up_hold_untold_or_tells_it_without_the_hold_is_reported()
 {
    let guide = format!("{RUNBOOKS}RB-route-standby-capacity.md");
    let entries = [
        entry("RB-route-standby-capacity", &guide, "investigation"),
        entry("RB-census", &format!("{RUNBOOKS}RB-census.md"), "procedure"),
    ];
    let held = [
        object(vec![
            ("field", text(WARM_UP_FLAG)),
            ("in", Value::Array(vec![Value::Bool(true)])),
        ]),
        object(vec![
            ("field", text("zones.flags.store")),
            ("in", Value::Array(vec![Value::Bool(false)])),
        ]),
    ];
    let rows: Vec<Value> = [
        (
            "fresh-held-zone-host",
            "RB-route-standby-capacity",
            &held[..],
        ),
        ("need-fresh", "RB-route-standby-capacity", &held[1..]),
        ("census-refused-full", "RB-census", &held[..]),
    ]
    .into_iter()
    .map(|(alarm, slug, guard)| {
        object(vec![
            ("id", text(alarm)),
            ("runbook", text(slug)),
            ("guard", Value::Array(guard.to_vec())),
        ])
    })
    .collect();
    let fires = "On the service of this\ntree `fresh-held-zone-host` fires with any fresh need, as \
                 `need-fresh` and\n`census-refused-full` do.\n";
    let quiet = fires.replace("fires with", "stays quiet under the warm-up hold with");
    let line = "| `fresh-held-zone-host` | ticket | It fires on this tree. | `holds.zone_host` | \
                Observation. |\n";
    let other = "| `need-fresh` | ticket | The row guards on no `zones.flags.warm-up`. | x | \
                 Observation. |\n";
    for text in [
        quiet.clone(),
        format!("{quiet}\n`fresh-held-zone-host` counts a fresh need.\n"),
        line.replace(
            "It fires",
            "The row guards on `zones.flags.warm-up` and stays quiet",
        ) + other,
    ] {
        assert_eq!(
            scanned(unheld(&rows, &entries, &page(&text))),
            Found::new(),
            "{text}"
        );
    }
    let contrary = fires.replace("fires with", "fires while the warm-up hold stays on with");
    for text in [
        fires.to_owned(),
        fires.replace("fires with", "stays quiet with"),
        format!("{line}{other}"),
        format!("{quiet}\n{fires}"),
        contrary.clone(),
        format!("{} The page stays quiet at night.\n", contrary.trim_end()),
        line.replace("It fires", "The row guards on `zones.flags.warm-up` and fires"),
        String::new(),
        fires.replace("of this\ntree", "of a\nwired tree"),
        "On the service of this tree the warm-up hold stays on.\n\n`fresh-held-zone-host` is quiet.\n"
            .to_owned(),
        quiet.replace("`fresh-held-zone-host`", "`fresh-held-zone-hosts`"),
    ] {
        assert_eq!(
            scanned(unheld(&rows, &entries, &page(&text))),
            found(&[("fresh-held-zone-host", &guide)]),
            "{text}"
        );
    }
}

#[test]
fn a_guide_that_reads_a_sealed_status_field_first_without_its_part_path_is_reported() {
    let guide = format!("{RUNBOOKS}RB-route-ownership.md");
    let entries = [
        entry("RB-route-ownership", &guide, "investigation"),
        entry(
            "RB-retirement",
            &format!("{RUNBOOKS}RB-retirement.md"),
            "procedure",
        ),
    ];
    let rows: Vec<Value> = [
        ("budget-attempts", "RB-route-ownership"),
        ("retirement-requested", "RB-retirement"),
    ]
    .into_iter()
    .map(|(alarm, slug)| object(vec![("id", text(alarm)), ("runbook", text(slug))]))
    .collect();
    let line = |first: &str| {
        format!(
            "| `budget-attempts` | ticket | The highest `E` is at 90 %. | {first} | Observation. |\n"
        )
    };
    let printed = "which `status.json` prints as `part.budgets.attempts`";
    let named = line(&format!("`zones.budgets.attempts`, {printed}"));
    let sealed = "which only `status.sealed` holds; its read is `TBD - BLOCKS EXECUTION`";
    let gate = "`gate` in `status.json`, which the sealed status holds as `zones.gate.state`";
    for text in [
        named.clone(),
        line(gate),
        line("`entries.flip`").replace("`E`", "`zones.budgets.attempts`"),
        line("the shard rows' `state`"),
        line(&format!(
            "`zones.budgets.attempts`, {printed}; the tool is `TBD - BLOCKS EXECUTION`"
        )),
    ] {
        assert_eq!(
            scanned(part_unnamed(&rows, &entries, &page(&text))),
            Found::new(),
            "{text}"
        );
    }
    for text in [
        line(&format!("`zones.budgets.attempts`, {sealed}")),
        line(&format!("`zones.budgets.attempts`, {printed} and {sealed}")),
        named.replace("`part.budgets.attempts`", "`part.budgets.generation`"),
        named.replace("`part.budgets.attempts`", "part.budgets.attempts"),
        line("`zones.budgets.attempts`"),
        line(&format!("`zones.owners_ended`, then {gate}")),
        line(&format!(
            "`zones.budgets.attempts` and `zones.budgets.lsn`, {printed}"
        )),
    ] {
        assert_eq!(
            scanned(part_unnamed(&rows, &entries, &page(&text))),
            found(&[("budget-attempts", &guide)]),
            "{text}"
        );
    }
}

fn paged(pages: &HashMap<String, String>) -> impl Fn(&str) -> Result<String, String> + '_ {
    |path| {
        pages
            .get(path)
            .cloned()
            .ok_or_else(|| format!("no page {path}"))
    }
}

#[test]
fn a_guide_that_drops_a_row_or_links_no_procedure_is_reported() {
    let guide = format!("{RUNBOOKS}RB-route-store.md");
    let degraded = format!("{RUNBOOKS}RB-store-degraded.md");
    let blocker = format!("{RUNBOOKS}RB-blocker.md");
    let entries = vec![
        entry("RB-route-store", &guide, "investigation"),
        entry("RB-store-degraded", &degraded, "procedure"),
        entry("RB-hold-store", &blocker, "procedure"),
    ];
    let rows: Vec<Value> = [
        ("store-regression", "page", "RB-route-store"),
        ("store-unread", "ticket", "RB-route-store"),
        ("hold-store", "page", "RB-hold-store"),
        ("store-orphan", "page", "RB-missing"),
    ]
    .into_iter()
    .map(|(alarm, severity, slug)| {
        object(vec![
            ("id", text(alarm)),
            ("severity", text(severity)),
            ("runbook", text(slug)),
        ])
    })
    .collect();
    let routed = "| `store-regression` | page | x | y | \
                  [RB-store-degraded](RB-store-degraded.md#store-restore) |\n| `store-unread` | ticket | \
                  x | y | Observation |\n";
    let files: HashMap<String, String> = [
        (degraded.as_str(), "# Store\n\n## Store restore\n"),
        (blocker.as_str(), "# Blocker\n"),
        ("docs/agents/guide.md", "# Guide\n\n## Status\n"),
    ]
    .into_iter()
    .map(|(path, page)| (path.to_owned(), page.to_owned()))
    .collect();
    let reader = |table: &str, extra: &[(&str, &str)]| {
        let mut pages = files.clone();
        for (path, page) in extra {
            pages.insert((*path).to_owned(), (*page).to_owned());
        }
        pages.insert(guide.clone(), table.to_owned());
        pages
    };
    let mut tables = Vec::new();
    let mut scan =
        |rows: &[Value], entries: &[Value], pages: &HashMap<String, String>, holder: &str| {
            tables.push(pages[holder].clone());
            scanned(unrouted(rows, entries, &paged(pages)))
        };
    assert_eq!(
        scan(&rows, &entries, &reader(routed, &[]), &guide),
        found(&[("store-orphan", "runbook RB-missing has no index entry")])
    );
    let renamed = [(degraded.as_str(), "# Store\n\n## Restoring the store\n")];
    assert_eq!(
        scan(&rows[..2], &entries, &reader(routed, &renamed), &guide),
        found(&[(
            "store-regression",
            &format!("{guide} links RB-store-degraded.md#store-restore, which is no anchor of it")
        )])
    );
    let lines: Vec<&str> = routed.lines().collect();
    let (first, second) = (lines[0], lines[1]);
    let link = "[RB-store-degraded](RB-store-degraded.md#store-restore) |";
    let ending = "#store-restore) |";
    let cell = "| y | [RB-store-degraded]";
    let anchored = "RB-store-degraded.md#store-restore";
    let zero = "holds 0 decision table lines";
    let unlinked = "links no procedure entry";
    for (table, why) in [
        (
            "| `store-unread` | ticket | x | y | Observation |\n".to_owned(),
            zero,
        ),
        (
            format!("{routed}| `store-regression` | page | again | y | z |\n"),
            "holds 2 decision table lines",
        ),
        (format!("```\n{first}\n```\n{second}\n"), zero),
        (format!("````\n```\n{first}\n```\n````\n{second}\n"), zero),
        (format!("```\n~~~\n{first}\n```\n{second}\n"), zero),
        (format!("<!--\n{first}\n-->\n{second}\n"), zero),
        (
            routed.replace("| page |", "| ticket |"),
            "reads no severity page",
        ),
        (
            routed.replace("| page | x |", "| page | `a | b` |"),
            "reads no severity page",
        ),
        (
            routed.replace(
                "RB-store-degraded](RB-store-degraded",
                "RB-route-store](RB-route-store",
            ),
            unlinked,
        ),
        (
            routed.replace(
                link,
                "Observation; [RB-store-degraded](RB-store-degraded.md) |",
            ),
            unlinked,
        ),
        (
            routed.replace(
                link,
                "observation; [RB-store-degraded](RB-store-degraded.md) |",
            ),
            unlinked,
        ),
        (
            routed.replace(
                link,
                "**Observation:** watch [RB-store-degraded](RB-store-degraded.md). |",
            ),
            unlinked,
        ),
        (
            routed.replace(
                link,
                "_`OBSERVATION`_ of [RB-store-degraded](RB-store-degraded.md) |",
            ),
            unlinked,
        ),
        (
            routed.replace(
                "| y | [RB-store-degraded](RB-store-degraded.md#store-restore) |",
                "| [RB-store-degraded](RB-store-degraded.md) | Escalate |",
            ),
            unlinked,
        ),
        (
            routed.replace(
                link,
                &format!(
                    "`a`: [RB-store-degraded](RB-store-degraded.md#store-restore). `b`: `{TBD}`; \
                     escalate. |"
                ),
            ),
            "ends a branch of it at a blocked act",
        ),
        (
            routed.replace(ending, "#store-restore). `b`: observation. |"),
            unlinked,
        ),
        (
            routed.replace(ending, "#store-restore). `b`: escalate to the owner. |"),
            unlinked,
        ),
        (
            routed.replace(
                ending,
                "#store-restore). `b`: [RB-route-store](RB-route-store.md). |",
            ),
            unlinked,
        ),
        (
            routed.replace(
                link,
                "Open [RB-store-degraded](RB-store-degraded.md) and ask whether it recovered? \
                 Otherwise escalate. |",
            ),
            unlinked,
        ),
        (
            routed.replace(ending, "#store-restore) now! Then escalate. |"),
            unlinked,
        ),
        (
            routed.replace(
                link,
                "[Did it recover?](RB-store-degraded.md) Otherwise escalate. |",
            ),
            unlinked,
        ),
        (
            routed.replace(
                link,
                "Open [RB-store-degraded](RB-store-degraded.md) (*if it holds.*) Otherwise \
                 escalate. |",
            ),
            unlinked,
        ),
        (
            routed.replace(anchored, "RB-gone.md"),
            "links RB-gone.md, which is no file",
        ),
        (
            routed.replace(anchored, "RB-store-degraded.md) [x](#missing"),
            "links #missing, which is no anchor of it",
        ),
        (
            routed.replace(cell, "| y [x](../gone/RB-gone.md) | [RB-store-degraded]"),
            "links ../gone/RB-gone.md, which is no file",
        ),
        (
            routed.replace(
                cell,
                "| y [x](../../agents/guide.md#gone) | [RB-store-degraded]",
            ),
            "links ../../agents/guide.md#gone, which is no anchor of it",
        ),
        (
            routed.replace(
                link,
                "`[RB-store-degraded](RB-store-degraded.md#store-restore)` |",
            ),
            unlinked,
        ),
        (
            routed.replace(
                link,
                "``[RB-store-degraded](RB-store-degraded.md#store-restore) ` `` |",
            ),
            unlinked,
        ),
    ] {
        let found: Vec<String> = scan(&rows[..2], &entries, &reader(&table, &[]), &guide)
            .into_iter()
            .filter(|(alarm, _)| alarm == "store-regression")
            .map(|(_, why)| why)
            .collect();
        assert!(found.join("; ").contains(why), "{table}");
    }
    let served = routed.replace(anchored, "RB-blocker.md");
    assert_eq!(
        scan(&rows[..2], &entries, &reader(&served, &[]), &guide),
        Found::new()
    );
    let nested = format!("{RUNBOOKS}routes/RB-route-store.md");
    let mut below = entries.clone();
    below[0] = entry("RB-route-store", &nested, "investigation");
    let up = routed.replace("](RB-store-degraded.md#", "](../RB-store-degraded.md#");
    let beside = |table: &str| {
        let mut pages = files.clone();
        pages.insert(nested.clone(), table.to_owned());
        pages
    };
    assert_eq!(
        scan(&rows[..2], &below, &beside(&up), &nested),
        Found::new()
    );
    assert_eq!(
        scan(&rows[..2], &below, &beside(routed), &nested),
        found(&[
            (
                "store-regression",
                &format!("{nested} links RB-store-degraded.md, which is no file")
            ),
            (
                "store-regression",
                &format!("{nested} links no procedure entry for it")
            ),
        ])
    );
    let outside = [
        ("/tmp/notes.md", "# Notes\n"),
        ("../notes.md", "# Notes\n"),
        ("notes.md", "# Notes\n"),
    ];
    let asked = |table: &str| {
        let pages = reader(table, &outside);
        let asked = RefCell::new(Vec::new());
        let logged = |path: &str| {
            asked.borrow_mut().push(path.to_owned());
            paged(&pages)(path)
        };
        scanned(unrouted(&rows[..2], &entries, &logged));
        asked.into_inner()
    };
    for link in ["/tmp/notes.md", "../../../../notes.md"] {
        let table = routed.replace(cell, &format!("| y [x]({link}) | [RB-store-degraded]"));
        assert_eq!(
            scan(&rows[..2], &entries, &reader(&table, &outside), &guide),
            found(&[(
                "store-regression",
                &format!("{guide} links {link}, which is no file")
            )])
        );
        let asked = asked(&table);
        assert!(
            !asked
                .iter()
                .any(|path| outside[..2].iter().any(|(page, _)| page == path)),
            "{link}: {asked:?}"
        );
    }
    let inside = routed.replace(cell, "| y [x](../../../notes.md) | [RB-store-degraded]");
    assert_eq!(
        scan(&rows[..2], &entries, &reader(&inside, &outside), &guide),
        Found::new()
    );
    assert!(asked(&inside).iter().any(|path| path == "notes.md"));
    let opened = "[RB-store-degraded](";
    for elsewhere in [
        routed.replace(cell, &format!("| `{TBD}` | [RB-store-degraded]")),
        routed.replace("| Observation |", &format!("| `{TBD}`; escalate |")),
        routed.replace(
            ending,
            "#store-restore). `b`: [RB-hold-store](RB-blocker.md). |",
        ),
        routed.replace(opened, "`a. b`: [RB-store-degraded]("),
        routed.replace(opened, "After the observation, [RB-store-degraded]("),
        routed.replace(
            opened,
            "When needed, e.g., after a retry open [RB-store-degraded](",
        ),
        routed.replace(
            opened,
            "On a hold (5 min.): or a halt.; open [RB-store-degraded](",
        ),
        routed.replace(opened, "`a? b! c`: [RB-store-degraded]("),
        routed.replace(
            opened,
            "Open ``recovered? no. yes`` then [RB-store-degraded](",
        ),
        routed.replace(
            opened,
            "Open `` `recovered`? no `` then [RB-store-degraded](",
        ),
        routed.replace(opened, "Recovered?No!Then [RB-store-degraded]("),
        routed.replace("| page | x |", "| page | a \\| b |"),
        routed.replace("| page | x |", "| page | a \\\\| b |"),
        routed.replace("| page | x |", "| page | a \\\\\\| b |"),
        routed.replace("](RB-store-degraded.md#", "](./RB-store-degraded.md#"),
        routed.replace(
            "](RB-store-degraded.md#",
            "](../failover/RB-store-degraded.md#",
        ),
        routed.replace(
            cell,
            "| y [x](../../agents/guide.md#status) | [RB-store-degraded]",
        ),
        routed.replace(opened, "`[x](RB-route-store.md)` [RB-store-degraded]("),
        routed.replace(opened, "`[old](gone.md)` [RB-store-degraded]("),
        routed.replace(cell, "| y ``[x](#missing) ` `` | [RB-store-degraded]"),
    ] {
        assert_eq!(
            scan(&rows[..2], &entries, &reader(&elsewhere, &[]), &guide),
            Found::new(),
            "{elsewhere}"
        );
    }
    assert_eq!(
        sentences("`a. b`: [x](RB-x.md#a. b). Two. Three"),
        ["`a. b`: [x](RB-x.md#a. b).", "Two.", "Three"]
    );
    assert_eq!(
        sentences("`a? b`: [x](RB-x.md#a! b)? Two! Three?! Four"),
        ["`a? b`: [x](RB-x.md#a! b)?", "Two!", "Three?!", "Four"]
    );
    assert_eq!(
        sentences("[One?](RB-x.md) Two.) **Three!** \"Four?\" v1.2 holds. `a.` b"),
        [
            "[One?](RB-x.md)",
            "Two.)",
            "**Three!**",
            "\"Four?\"",
            "v1.2 holds.",
            "`a.` b"
        ]
    );
    let dropped =
        "| `store-regression` | page | x | y | [RB-store-degraded](RB-store-degraded.md) |\n";
    assert_eq!(
        scan(&rows[..2], &entries, &reader(dropped, &[]), &guide),
        found(&[(
            "store-unread",
            &format!("{guide} holds 0 decision table lines for it")
        )])
    );
    let cells: Vec<Value> = tables
        .iter()
        .map(|table| {
            Value::Array(
                table_lines(table)
                    .into_iter()
                    .map(|(_, line)| {
                        Value::Array(cells_of(line).iter().map(|cell| text(cell)).collect())
                    })
                    .collect(),
            )
        })
        .collect();
    let Value::Array(recorded) = json::parse_unique(PLANTED_CELLS)
        .unwrap_or_else(|error| panic!("the recorded cells read as JSON: {error}"))
    else {
        panic!("the recorded cells are no list");
    };
    assert_eq!(cells.len(), recorded.len());
    for (at, (table, (cells, recorded))) in
        tables.iter().zip(cells.iter().zip(&recorded)).enumerate()
    {
        assert_eq!(cells, recorded, "{at}: {table}");
    }
}
