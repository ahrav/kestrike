use std::path::{Path, PathBuf};

use super::{DERIVED, SAMPLES, samples, scenario_lines, stored, test_lanes};
use crate::json::Value;
use crate::selector::command::load_declared;
use crate::text::Text;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn declared() -> Value {
    load_declared(&top())
        .expect("the checkout's inventory loads")
        .0
}

#[test]
fn the_samples_name_every_test_row_of_the_inventory_in_its_order() {
    let inventory = declared();
    let rows = samples(&inventory).expect("every row has sample lines");
    let ids: Vec<String> = test_lanes(&inventory)
        .into_iter()
        .flat_map(|(_, lane)| super::lane_rows(lane).iter().map(super::row_id))
        .collect();
    let named: Vec<String> = rows.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(named, ids);
    assert!(rows.iter().all(|(_, lines)| !lines.is_empty()));
}

#[test]
fn the_stored_rows_are_the_test_rows_less_the_two_derived_ones() {
    let Some(Value::Object(stored_rows)) = super::at(&SAMPLES, &["rows"]) else {
        panic!("the sample file holds its rows");
    };
    assert_eq!(stored_rows.len(), 52);
    for id in DERIVED {
        assert!(stored(id).is_none(), "{id}");
    }
}

#[test]
fn a_row_without_sample_lines_is_refused() {
    let mut inventory = declared();
    let Value::Object(object) = &mut inventory else {
        panic!("an object");
    };
    let Some(Value::Object(lanes)) = object.get_mut("qualified") else {
        panic!("the qualified map");
    };
    let Some(Value::Object(lane)) = lanes.get_mut("campaigns") else {
        panic!("the campaigns lane");
    };
    let Some(Value::Array(rows)) = lane.get_mut("rows") else {
        panic!("its rows");
    };
    let Value::Object(row) = &mut rows[0] else {
        panic!("a row");
    };
    row.insert("id", Value::String(Text::from("a-row-with-no-samples")));
    let refused = samples(&inventory).expect_err("the row has no sample lines");
    assert_eq!(
        refused.to_string(),
        "the qualified row a-row-with-no-samples has no sample lines"
    );
}

#[test]
fn the_fleet_scenario_lines_close_with_the_count_the_situations_and_the_digests() {
    let inventory = declared();
    let (_, lane) = test_lanes(&inventory)
        .into_iter()
        .find(|(name, _)| **name == "long-run")
        .expect("the long-run lane");
    let row = super::lane_rows(lane)
        .iter()
        .find(|row| super::row_id(row) == "fleet-scenarios")
        .expect("the fleet-scenarios row");
    let lines = scenario_lines(row).expect("the lines build");
    // The sweep's lines close with the digest rows of 126 scenarios under each fresh process's label
    // and the digests line. The digest case's lines follow: the same rows with no label.
    let (closing, rows) = (lines.len() - 1 - 126, 2 * 126);
    let tail: Vec<String> = [closing - rows - 2, closing - rows - 1, closing]
        .iter()
        .map(|at| lines[*at].to_string())
        .collect();
    assert!(tail[0].starts_with("fleet: scenarios: "), "{tail:?}");
    assert!(tail[0].ends_with(" hostile runs ended in their required outcome on roots 1 to 16, each replayed to an equal report"));
    assert!(
        tail[1].starts_with("fleet: situations reached: "),
        "{tail:?}"
    );
    assert_eq!(
        tail[2],
        "fleet: 126 scenario digests of root 1 reported alike by two fresh processes"
    );
    let starts = |lines: &[Text], start: &str| {
        let start = Text::from(start);
        lines.iter().all(|line| line.starts_with(&start))
    };
    assert!(starts(&lines[closing - rows..closing], "fleet: process "));
    assert!(starts(&lines[closing + 1..], "fleet: scenario-digest "));
    let judged = crate::selector::fleet_scenarios::tests::judged_lines(row, &lines)
        .expect("the judge reads the row");
    assert_eq!(judged, Vec::<Text>::new());
}

const SITUATIONS: &str = "fleet: situations reached: ";

/// The `fleet-scenarios` row of the checkout's inventory with the lines of its sample run.
fn fleet_sample() -> (Value, Vec<Text>) {
    let inventory = declared();
    let (_, lane) = test_lanes(&inventory)
        .into_iter()
        .find(|(name, _)| **name == "long-run")
        .expect("the long-run lane");
    let row = super::lane_rows(lane)
        .iter()
        .find(|row| super::row_id(row) == "fleet-scenarios")
        .expect("the fleet-scenarios row")
        .clone();
    let lines = scenario_lines(&row).expect("the lines build");
    (row, lines)
}

fn reasons(row: &Value, lines: &[Text]) -> Vec<String> {
    crate::selector::fleet_scenarios::tests::judged_lines(row, lines)
        .expect("the judge reads the row")
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_count_moved_between_two_names_at_an_unchanged_sum_is_refused_by_both_names() {
    let (row, mut lines) = fleet_sample();
    let at = lines
        .iter()
        .position(|line| line.starts_with(&Text::from(SITUATIONS)))
        .expect("the situations line");
    let line = lines[at].to_string();
    let mut items: Vec<(&str, u32)> = line[SITUATIONS.len()..]
        .split(", ")
        .map(|item| {
            let (name, count) = item.rsplit_once(' ').expect("a name and a count");
            (name, count.parse().expect("a count"))
        })
        .collect();
    let last = items.len() - 1;
    let (lowered, raised) = (items[last - 1], items[last]);
    items[last - 1].1 -= 1;
    items[last].1 += 1;
    let moved: Vec<String> = items
        .iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
    lines[at] = Text::from(format!("{SITUATIONS}{}", moved.join(", ")));
    assert_eq!(
        reasons(&row, &lines),
        [
            format!(
                "the situations line counts {} of {}, {} runs reach it",
                lowered.1 - 1,
                lowered.0,
                lowered.1
            ),
            format!(
                "the situations line counts {} of {}, {} runs reach it",
                raised.1 + 1,
                raised.0,
                raised.1
            ),
        ]
    );
}

/// `recounted` is `lines` with the items of its situations line as `change` leaves them.
fn recounted(lines: &[Text], change: impl FnOnce(&mut Vec<(String, u32)>)) -> Vec<Text> {
    let mut lines = lines.to_vec();
    let at = lines
        .iter()
        .position(|line| line.starts_with(&Text::from(SITUATIONS)))
        .expect("the situations line");
    let line = lines[at].to_string();
    let mut items: Vec<(String, u32)> = line[SITUATIONS.len()..]
        .split(", ")
        .map(|item| {
            let (name, count) = item.rsplit_once(' ').expect("a name and a count");
            (name.to_owned(), count.parse().expect("a count"))
        })
        .collect();
    change(&mut items);
    let written: Vec<String> = items
        .iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
    lines[at] = Text::from(format!("{SITUATIONS}{}", written.join(", ")));
    lines
}

/// `veto` is the one situation of `false-suspicion`, which runs on 16 roots, and of no other scenario.
#[test]
fn a_name_the_row_declares_for_no_scenario_is_refused_on_the_situations_line() {
    let (row, lines) = fleet_sample();
    let undeclared = recounted(&lines, |items| {
        items.push(("zone-unheard-of".to_owned(), 16))
    });
    assert_eq!(
        reasons(&row, &undeclared),
        ["the situations line counts 16 of zone-unheard-of, 0 runs reach it"]
    );
    let twice = recounted(&lines, |items| items.push(("veto".to_owned(), 16)));
    assert_eq!(
        reasons(&row, &twice),
        ["the situations line names veto 2 times"]
    );
    let unreached = recounted(&lines, |items| {
        items.push(("zone-unheard-of".to_owned(), 0))
    });
    assert_eq!(
        reasons(&row, &unreached),
        ["the situations line counts 0 of zone-unheard-of, 0 runs reach it"]
    );
}

#[test]
fn a_declared_name_that_the_situations_line_lacks_or_counts_at_zero_is_refused() {
    let (row, lines) = fleet_sample();
    let lacking = recounted(&lines, |items| items.retain(|(name, _)| name != "veto"));
    assert_eq!(
        reasons(&row, &lacking),
        ["the situations line lacks veto, 16 runs reach it"]
    );
    let unreached = recounted(&lines, |items| {
        let veto = items.iter_mut().find(|(name, _)| name == "veto");
        veto.expect("the line names veto").1 = 0;
    });
    assert_eq!(
        reasons(&row, &unreached),
        ["the situations line counts 0 of veto, 16 runs reach it"]
    );
}

/// No scenario of the checkout's row names one situation twice, in its group of `judged` or in its
/// entry of `hostile`, so the count of the runs that require a situation is the count of the places
/// in which the run lines name it. A changed table that names one twice does not pass the
/// selector's check: the sample's run line names a situation once, as a run reaches it, behind the
/// count of the places its scenario's list holds, so a name that the list holds twice leaves the
/// lane's sample run uncredited: the judge holds a run line to as many names as it counts reached.
/// The situations line agrees with the run lines, which name `retirement-requested` once for each
/// run of `foreign`.
#[test]
fn a_name_that_a_scenario_names_twice_leaves_its_sample_run_uncredited() {
    let (mut row, _) = fleet_sample();
    let mut lists = Vec::new();
    if let Some(Value::Array(groups)) = super::at(&row, &["judged"]) {
        lists.extend(groups.iter().map(|group| super::at(group, &["situations"])));
    }
    if let Some(Value::Object(hostile)) = super::at(&row, &["hostile"]) {
        lists.extend(
            hostile
                .iter()
                .map(|(_, entry)| super::at(entry, &["situations"])),
        );
    }
    assert_eq!(lists.len(), 63 + 5);
    for names in lists.into_iter().map(super::text_list) {
        let distinct: std::collections::BTreeSet<&Text> = names.iter().collect();
        assert_eq!(distinct.len(), names.len(), "{names:?}");
    }
    let Value::Object(object) = &mut row else {
        panic!("the row is an object");
    };
    let Some(Value::Object(hostile)) = object.get_mut("hostile") else {
        panic!("the hostile table");
    };
    let Some(Value::Object(foreign)) = hostile.get_mut("foreign") else {
        panic!("the foreign entry");
    };
    let twice = ["retirement-requested"; 2].map(|name| Value::String(Text::from(name)));
    foreign.insert("situations", Value::Array(twice.to_vec()));
    let lines = scenario_lines(&row).expect("the lines build");
    let each: Vec<String> = (1..=16)
        .map(|root| format!("foreign root {root} counts 2 situations reached and names 1"))
        .collect();
    assert_eq!(reasons(&row, &lines), each);
}

/// The counts of the `fleet-scenarios` row, from the row's own tables and its sample run: 125
/// entries, 120 of them legal and 5 hostile; 2,000 members, one for each entry on each of the roots
/// 1 to 16, so 1,920 of legal entries and 80 of hostile ones; 114 situations that the entries
/// require, each on the situations line; and 126 digest rows of a process, one for each entry and
/// one for the drawn cycles. The record `fleet-scenarios-end-in-their-required-outcomes` names this
/// case beside each count that its earlier words give otherwise.
#[test]
fn the_row_holds_125_entries_2000_member_lines_114_situations_and_126_digest_rows() {
    let (row, lines) = fleet_sample();
    let listed = |holder: &Value, key: &str| super::text_list(super::at(holder, &[key]));
    let (mut legal, mut hostile, mut situations) = (Vec::new(), Vec::new(), Vec::new());
    if let Some(Value::Array(groups)) = super::at(&row, &["judged"]) {
        for group in groups {
            legal.extend(listed(group, "scenarios"));
            situations.extend(listed(group, "situations"));
        }
    }
    if let Some(Value::Object(entries)) = super::at(&row, &["hostile"]) {
        for (name, entry) in entries.iter() {
            hostile.push(name.clone());
            situations.extend(listed(entry, "situations"));
        }
    }
    assert_eq!((legal.len(), hostile.len()), (120, 5));
    let members = listed(&row, "members");
    assert_eq!(members.len(), 2000);
    let members_of = |names: &[Text]| -> usize {
        let named = |member: &&Text| names.contains(&super::scenario_name(member));
        members.iter().filter(named).count()
    };
    assert_eq!((members_of(&legal), members_of(&hostile)), (1920, 80));
    for name in legal.iter().chain(&hostile) {
        let roots: Vec<Text> = (1..=16)
            .map(|root| Text::from(format!("{name} root {root}")))
            .collect();
        let own: Vec<Text> = members
            .iter()
            .filter(|member| super::scenario_name(member) == *name)
            .cloned()
            .collect();
        assert_eq!(own, roots, "{name}");
    }
    let distinct: std::collections::BTreeSet<Text> = situations.into_iter().collect();
    assert_eq!(distinct.len(), 114);
    let starts = |start: &str| {
        let start = Text::from(start);
        lines.iter().filter(|line| line.starts_with(&start)).count()
    };
    assert_eq!(starts("fleet: scenario "), 2000);
    assert_eq!(
        starts("fleet: scenarios: 1920 legal runs passed and 80 hostile runs "),
        1
    );
    assert_eq!(situation_items(&lines).len(), 114);
    assert_eq!(starts(UNLABELLED), 126);
    assert_eq!(starts("fleet: process 1 scenario-digest "), 126);
    assert_eq!(starts("fleet: 126 scenario digests of root 1 "), 1);
}

/// The situations the checkout's row names for the legal scenario `name`.
fn declared_situations(row: &Value, name: &str) -> Vec<String> {
    let Some(Value::Array(groups)) = super::at(row, &["judged"]) else {
        panic!("the judged table");
    };
    let group = groups
        .iter()
        .find(|group| {
            super::text_list(super::at(group, &["scenarios"]))
                .iter()
                .any(|held| *held == name)
        })
        .expect("the scenario's group");
    super::text_list(super::at(group, &["situations"]))
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// A run line in three parts: the text ahead of `; situations `, what the line says of its situations,
/// and the identity behind `; identity `.
fn run_parts(line: &Text) -> [String; 3] {
    let line = line.to_string();
    let (front, rest) = line.split_once("; situations ").expect("the counts");
    let (observed, identity) = rest.split_once("; identity ").expect("the identity");
    [front, observed, identity].map(str::to_owned)
}

/// `impaired-brief` and `impaired-reread` judge the same verdicts and require five situations each, two
/// of them absent from the other's list. Two runs that exchange what their lines say of their
/// situations keep every count: each line counts five of five, and each name stands on as many run
/// lines as before. The judge refuses both lines, because each names two situations that its scenario
/// does not require.
#[test]
fn two_runs_that_exchange_the_situations_they_reached_at_equal_counts_are_refused() {
    let (row, mut lines) = fleet_sample();
    assert_eq!(reasons(&row, &lines), Vec::<String>::new());
    let (brief, reread) = ("impaired-brief", "impaired-reread");
    let names = [brief, reread].map(|name| declared_situations(&row, name));
    for (own, other) in [(&names[0], &names[1]), (&names[1], &names[0])] {
        assert_eq!(own.len(), 5, "{own:?}");
        let lacking = own.iter().filter(|name| !other.contains(name)).count();
        assert_eq!(lacking, 2, "{own:?} against {other:?}");
    }
    let place = |name: &str| {
        let start = Text::from(format!("fleet: scenario {name} root 2 "));
        let found = lines.iter().position(|line| line.starts_with(&start));
        found.expect("the run line")
    };
    let places = [place(brief), place(reread)];
    let parts = places.map(|at| run_parts(&lines[at]));
    let counts = |observed: &str| observed.split(' ').take(3).collect::<Vec<_>>().join(" ");
    assert_eq!(parts.each_ref().map(|part| counts(&part[1])), ["5 of 5"; 2]);
    for (at, (own, other)) in [(0, 1), (1, 0)].into_iter().enumerate() {
        let [front, _, identity] = &parts[own];
        let observed = &parts[other][1];
        lines[places[at]] = Text::from(format!(
            "{front}; situations {observed}; identity {identity}"
        ));
    }
    let listed = |names: &[String]| {
        let quoted: Vec<String> = names.iter().map(|name| format!("'{name}'")).collect();
        format!("[{}]", quoted.join(", "))
    };
    assert_eq!(
        reasons(&row, &lines),
        [
            format!(
                "{brief} root 2 reaches {}, the row names {} for its scenario",
                listed(&names[1]),
                listed(&names[0])
            ),
            format!(
                "{reread} root 2 reaches {}, the row names {} for its scenario",
                listed(&names[0]),
                listed(&names[1])
            ),
        ]
    );
}

/// Writes `names` into the brackets of the run line of `scenario` on `root` and leaves its two counts.
fn name_run(lines: &mut [Text], scenario: &str, root: u32, names: &[&str]) {
    let start = Text::from(format!("fleet: scenario {scenario} root {root} "));
    let found = lines.iter().position(|line| line.starts_with(&start));
    let at = found.expect("the run line");
    let [front, observed, identity] = run_parts(&lines[at]);
    let (counts, _) = observed.split_once(" [").expect("the names");
    lines[at] = Text::from(format!(
        "{front}; situations {counts} [{}]; identity {identity}",
        names.join(", ")
    ));
}

/// The items of the sample's situations line: each name with its count, in the line's order.
fn situation_items(lines: &[Text]) -> Vec<(String, u32)> {
    let start = Text::from(SITUATIONS);
    let found = lines.iter().find(|line| line.starts_with(&start));
    let line = found.expect("the situations line").to_string();
    let item = |item: &str| {
        let (name, count) = item.rsplit_once(' ').expect("a name and a count");
        (name.to_owned(), count.parse().expect("a count"))
    };
    line[SITUATIONS.len()..].split(", ").map(item).collect()
}

/// The judge holds each name of a run line to its scenario's list and counts it: a line names no
/// situation more often than the list holds it. `handoff` requires `handoff-committed` and
/// `target-lineage-served`. Two of its runs that each name one of the two twice keep every count: each
/// line counts two of two, each name is one the scenario requires, and each name stands in as many
/// places of the run lines as before. The judge refuses both lines. It holds a hostile run the same
/// way: `restart-stale-current-read` requires `restart-regressed` alone, and its run that names
/// `fault-healed`, which another entry requires, is refused, though the situations line counts the
/// names as the run lines hold them. The judge holds no order: it takes a legal and a hostile run that
/// name what their scenarios require in another order.
#[test]
fn a_name_counts_once_for_each_place_of_its_scenario_s_list_on_a_legal_and_a_hostile_run() {
    let (row, sample) = fleet_sample();
    let handoff = ["handoff-committed", "target-lineage-served"];
    assert_eq!(declared_situations(&row, "handoff"), handoff);
    let hostile = |name: &str| {
        let names = super::text_list(super::at(&row, &["hostile", name, "situations"]));
        names.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    assert_eq!(hostile("restart-stale-current-read"), ["restart-regressed"]);
    assert_eq!(
        hostile("restart-lost-write"),
        ["fault-healed", "restart-regressed"]
    );

    let mut lines = sample.clone();
    name_run(&mut lines, "handoff", 2, &[handoff[0], handoff[0]]);
    name_run(&mut lines, "handoff", 3, &[handoff[1], handoff[1]]);
    assert_eq!(
        reasons(&row, &lines),
        [
            "handoff root 2 reaches ['handoff-committed', 'handoff-committed'], the row names ['handoff-committed', 'target-lineage-served'] for its scenario",
            "handoff root 3 reaches ['target-lineage-served', 'target-lineage-served'], the row names ['handoff-committed', 'target-lineage-served'] for its scenario",
        ]
    );

    let mut lines = sample.clone();
    name_run(
        &mut lines,
        "restart-stale-current-read",
        2,
        &["fault-healed"],
    );
    let lines = recounted(&lines, |items| {
        for (name, count) in items {
            match name.as_str() {
                "fault-healed" => *count += 1,
                "restart-regressed" => *count -= 1,
                _ => {}
            }
        }
    });
    assert_eq!(
        reasons(&row, &lines),
        [
            "restart-stale-current-read root 2 reaches ['fault-healed'], the row names ['restart-regressed'] for its scenario"
        ]
    );

    let mut lines = sample.clone();
    name_run(&mut lines, "handoff", 2, &[handoff[1], handoff[0]]);
    name_run(
        &mut lines,
        "restart-lost-write",
        4,
        &["restart-regressed", "fault-healed"],
    );
    assert_eq!(reasons(&row, &lines), Vec::<String>::new());
}

/// A run whose lines hold their two counts and no bracketed field, as a worker printed them before a
/// run line named what it reached, gives the judge no run line: each is a scenario line outside the
/// form, the count line's runs stand on no line, and each name of the situations line stands in no
/// place of a run line. The row's verdict on that run gives no credit: the member expression takes no
/// line of it, so each member is skipped, and the judge's reasons follow that one of the members.
#[test]
fn a_run_whose_lines_hold_no_bracketed_field_is_read_as_no_run_line_and_earns_no_credit() {
    let (row, mut lines) = fleet_sample();
    let mut runs = 0;
    for line in &mut lines {
        if !line.starts_with(&Text::from("fleet: scenario ")) {
            continue;
        }
        let [front, observed, identity] = run_parts(line);
        let (counts, _) = observed.split_once(" [").expect("the names");
        *line = Text::from(format!("{front}; situations {counts}; identity {identity}"));
        runs += 1;
    }
    assert_eq!(runs, 2000);
    let mut expected: Vec<String> = [
        "2000 scenario lines are outside the run line's form",
        "the count line names 1920 legal and 80 hostile runs, the lines 0 and 0",
        "0 hostile runs, [] among those repeated or outside roots 1 to 16, where the row's hostile scenarios need 80",
    ]
    .map(str::to_owned)
    .to_vec();
    let items = situation_items(&lines);
    assert!(items.len() > 100, "{items:?}");
    expected.extend(items.iter().map(|(name, count)| {
        format!("the situations line counts {count} of {name}, 0 runs reach it")
    }));
    assert_eq!(reasons(&row, &lines), expected);

    let unlabelled = Text::from(UNLABELLED);
    let (own, swept): (Vec<Text>, Vec<Text>) = lines
        .into_iter()
        .partition(|line| line.starts_with(&unlabelled));
    let inventory = declared();
    let (credited, found) = fleet_verdict(long_run_lane(&inventory), &two_tests(&swept, &own));
    assert!(!credited);
    let members = ["skipped members ['"];
    assert_eq!(found.len(), members.len() + expected.len());
    for (reason, start) in found.iter().zip(members) {
        assert!(reason.starts_with(start), "no reason of {start}");
    }
    assert_eq!(found[members.len()..], expected);
}

/// The digest row of `name` on root 1 under `label` in `credit`: `process 1 ` and `process 2 ` name the
/// two fresh processes, and the empty label gives the row of the lane's own process.
fn credited_row(label: &str, name: &str, credit: &str) -> Text {
    Text::from(format!(
        "fleet: {label}scenario-digest {name} root 1: {credit}; digest {}",
        "5a".repeat(32)
    ))
}

/// [`credited_row`] of a scenario that requires `pass`.
fn digest_row(label: &str, name: &str) -> Text {
    credited_row(label, name, "pass")
}

#[test]
fn a_process_s_dropped_digest_row_of_impaired_reread_is_refused_under_an_unchanged_closing_line() {
    let (row, sample) = fleet_sample();
    let digest = |line: &Text| {
        let line = line.to_string();
        line.starts_with("fleet: process ") || line.starts_with("fleet: scenario-digest ")
    };
    let mut lines: Vec<Text> = sample.into_iter().filter(|line| !digest(line)).collect();
    let closing = " scenario digests of root 1 reported alike by two fresh processes";
    let closes = |lines: &[Text]| {
        let ends = |line: &&Text| line.to_string().ends_with(closing);
        lines.iter().filter(ends).count()
    };
    assert_eq!(closes(&lines), 1);
    let mut names: Vec<String> = Vec::new();
    for member in super::text_list(super::at(&row, &["members"])) {
        let name = super::scenario_name(&member).to_string();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.push("cycles".to_owned());
    // Each row holds the credit its scenario requires: its hostile entry's, and `pass` without one.
    let credit = |name: &str| match super::at(&row, &["hostile", name, "credit"]) {
        Some(Value::String(credit)) => credit.to_string(),
        _ => "pass".to_owned(),
    };
    for label in ["", "process 1 ", "process 2 "] {
        lines.extend(
            names
                .iter()
                .map(|name| credited_row(label, name, &credit(name))),
        );
    }
    assert_eq!(reasons(&row, &lines), Vec::<String>::new());
    let dropped = digest_row("process 2 ", "impaired-reread");
    lines.retain(|line| *line != dropped);
    assert_eq!(closes(&lines), 1);
    assert_eq!(
        reasons(&row, &lines),
        ["process 2 reports no digest row of impaired-reread root 1"]
    );
}

/// `sampled` is the sample run of the checkout's row with `change` made to its lines.
fn sampled(change: impl FnOnce(&mut Vec<Text>)) -> Vec<String> {
    let (row, mut lines) = fleet_sample();
    change(&mut lines);
    reasons(&row, &lines)
}

/// `fault` is the sentence of the fault the judge returns for the sample run's lines against the
/// checkout's row as `change` leaves it.
fn fault(change: impl FnOnce(&mut crate::json::Object)) -> String {
    let (mut row, lines) = fleet_sample();
    let Value::Object(object) = &mut row else {
        panic!("the row is an object");
    };
    change(object);
    match crate::selector::fleet_scenarios::tests::judged_lines(&row, &lines) {
        Err(crate::selector::Error::Fault(sentence)) => sentence.to_string(),
        other => panic!("a fault, not {other:?}"),
    }
}

#[test]
fn members_and_situations_the_judge_cannot_read_are_faults_that_name_them() {
    let number = || Value::Integer(crate::json::Integer::from(7u64));
    let member = Value::String(Text::from("restarts-six root 1"));
    let without_members = fault(|row| {
        let mut kept = crate::json::Object::new();
        for (key, value) in row.iter().filter(|(key, _)| *key != "members") {
            kept.insert(key.clone(), value.clone());
        }
        *row = kept;
    });
    assert_eq!(
        without_members,
        "the judge cannot read `members` of the row: it is absent"
    );
    assert_eq!(
        fault(|row| row.insert("members", number())),
        "the judge cannot read the row's `members`: it is of type int"
    );
    assert_eq!(
        fault(|row| row.insert("members", Value::Array(vec![member, number()]))),
        "the judge cannot read a member of the row: it is of type int"
    );
    let named = |names: Vec<Value>| Value::Array(names);
    let entry = fault(|row| {
        let Some(Value::Object(hostile)) = row.get_mut("hostile") else {
            panic!("the hostile table");
        };
        let Some(Value::Object(foreign)) = hostile.get_mut("foreign") else {
            panic!("the foreign entry");
        };
        foreign.insert("situations", named(vec![number()]));
    });
    assert_eq!(
        entry,
        "the judge cannot read a situation name of the hostile entry foreign: it is of type int"
    );
    let group = fault(|row| {
        let Some(Value::Array(judged)) = row.get_mut("judged") else {
            panic!("the judged table");
        };
        let Value::Object(first) = &mut judged[0] else {
            panic!("a group");
        };
        let veto = Value::String(Text::from("veto"));
        first.insert("situations", named(vec![veto, number()]));
    });
    assert_eq!(
        group,
        "the judge cannot read a situation name of a group of `judged`: it is of type int"
    );
}

#[test]
fn the_sample_run_holds_each_process_s_digest_rows_and_the_digests_line_credits_nothing_alone() {
    assert_eq!(sampled(|_| ()), Vec::<String>::new());
    let row = |line: &Text| line.to_string().contains("scenario-digest ");
    let found = sampled(|lines| lines.retain(|line| !row(line)));
    assert_eq!(found.len(), 3 * 126, "{found:?}");
    assert_eq!(
        found[0],
        "the lane's process reports no digest row of restarts-six root 1"
    );
    assert_eq!(
        found[3 * 126 - 1],
        "process 2 reports no digest row of cycles root 1"
    );
    let closes = |line: &Text| line.to_string().contains(" scenario digests of root 1 ");
    assert_eq!(
        sampled(|lines| lines.retain(|line| !row(line) && !closes(line))),
        Vec::<String>::new()
    );
}

#[test]
fn a_changed_value_a_missing_cycles_row_and_a_third_label_are_each_refused() {
    let value = format!("pass; digest {}", "5a".repeat(32));
    let changed = format!("pass; digest {}", "5b".repeat(32));
    let stall = digest_row("process 1 ", "stall");
    let found = sampled(|lines| {
        let at = lines.iter().position(|line| *line == stall);
        let at = at.expect("the row of stall under process 1");
        lines[at] = lines[at].replace(&Text::from("5a"), &Text::from("5b"));
    });
    assert_eq!(
        found,
        [format!(
            "process 1 reports {changed} for stall root 1, the lane's process {value}"
        )]
    );
    let racing = digest_row("process 2 ", "racing");
    let found = sampled(|lines| {
        let at = lines.iter().position(|line| *line == racing);
        let at = at.expect("the row of racing under process 2");
        lines[at] = lines[at].replace(&Text::from("5a"), &Text::from("5b"));
    });
    assert_eq!(
        found,
        [format!(
            "process 2 reports {changed} for racing root 1, the lane's process {value}"
        )]
    );
    let cycles = digest_row("process 2 ", "cycles");
    assert_eq!(
        sampled(|lines| lines.retain(|line| *line != cycles)),
        ["process 2 reports no digest row of cycles root 1"]
    );
    let third = digest_row("process 3 ", "impaired-reread");
    assert_eq!(
        sampled(|lines| lines.push(third)),
        ["process 3 reports 1 digest rows, where the lane starts processes 1 and 2"]
    );
    let own = digest_row("", "stall");
    assert_eq!(
        sampled(|lines| lines.retain(|line| *line != own)),
        ["the lane's process reports no digest row of stall root 1"]
    );
    assert_eq!(
        sampled(|lines| lines.push(digest_row("process 2 ", "stall"))),
        ["process 2 reports 2 digest rows of stall root 1"]
    );
}

#[test]
fn a_digest_row_outside_the_membership_or_the_form_and_a_miscounting_digests_line_are_refused() {
    let unnamed = Text::from(format!(
        "fleet: process 1 scenario-digest zone-unheard-of root 1: pass; digest {}",
        "5a".repeat(32)
    ));
    assert_eq!(
        sampled(|lines| lines.push(unnamed)),
        ["process 1 reports 1 digest rows outside the row's scenarios on root 1"]
    );
    let second = Text::from(format!(
        "fleet: scenario-digest stall root 2: pass; digest {}",
        "5a".repeat(32)
    ));
    assert_eq!(
        sampled(|lines| lines.push(second)),
        ["the lane's process reports 1 digest rows outside the row's scenarios on root 1"]
    );
    let cut = Text::from("fleet: process 2 scenario-digest stall root 1: ");
    assert_eq!(
        sampled(|lines| lines.push(cut)),
        ["1 digest rows are outside the row's form"]
    );
    let closing = Text::from(" scenario digests of root 1 reported alike by two fresh processes");
    let recount = |count: &str| {
        let counted = Text::from(format!("fleet: {count}{closing}"));
        sampled(|lines| {
            let at = lines.iter().position(|line| line.ends_with(&closing));
            lines[at.expect("the digests line")] = counted;
        })
    };
    assert_eq!(
        recount("124"),
        [
            "the digests line counts 124 scenario digests, the row's members name 126 with the drawn cycles"
        ]
    );
    let twice = Text::from(format!("fleet: 126{closing}"));
    assert_eq!(
        sampled(|lines| lines.push(twice)),
        ["2 lines close the scenario digests"]
    );
}

/// `valued` is the sample run with the value of the three digest rows of `name`, the lane's own and
/// those of both fresh processes, replaced by `value`. It replaces the values and adds no row, so the
/// names, the digests line and its count stand as the sample has them.
fn valued(name: &str, value: &str) -> Vec<String> {
    sampled(|lines| {
        for label in ["", "process 1 ", "process 2 "] {
            let start = format!("fleet: {label}scenario-digest {name} root 1: ");
            let at = lines
                .iter()
                .position(|line| line.starts_with(&Text::from(start.as_str())));
            lines[at.expect("the row of the scenario")] = Text::from(format!("{start}{value}"));
        }
    })
}

#[test]
fn three_equal_values_of_one_scenario_that_hold_no_digest_are_rows_outside_the_form() {
    // The worker writes a digest row's value as its run's credit word, `; digest ` and the 64
    // lower-case hexadecimal digits of the report's hash (`digest_line` of the fleet's catalog), and
    // the credit word is one of four (`Verdict::word`): `pass`, `FAIL [rule] at place`,
    // `inconclusive [why]` and `unrun [why]`. `stall` is a legal scenario, whose rows require `pass`.
    let hash = "5a".repeat(32);
    let outside = [
        "pass".to_owned(),
        hash.clone(),
        format!("digest {hash}"),
        format!("pass; digest {}", &hash[1..]),
        format!("pass; digest {hash}5"),
        format!("pass; digest {}", hash.to_uppercase()),
        format!("pass; digest {hash} "),
        format!("passed; digest {hash}"),
        format!("pass; unrun [why]; digest {hash}"),
        format!("FAIL [rule]; digest {hash}"),
        format!("unrun why; digest {hash}"),
    ];
    for value in outside {
        assert_eq!(
            valued("stall", &value),
            [
                "3 digest rows are outside the row's form",
                "the lane's process reports no digest row of stall root 1",
                "process 1 reports no digest row of stall root 1",
                "process 2 reports no digest row of stall root 1",
            ],
            "{value}"
        );
    }
    let written = format!("pass; digest {}", "0f".repeat(32));
    assert_eq!(valued("stall", &written), Vec::<String>::new());
}

/// A judge that compares the three values of a scenario with one another and not their credit with
/// the one the scenario requires credits three equal rows that report a failed or an incomplete run.
/// Each value here stands inside the row's form and is written alike into the lane's own row and into
/// both fresh processes' rows. `stall` is a legal scenario; `foreign` holds an entry of the row's
/// `hostile` table, whose `credit` is the failure below; `cycles` names the drawn cycles, which have
/// no run line.
#[test]
fn three_equal_rows_of_a_scenario_are_credited_in_the_credit_it_requires_and_in_no_other() {
    let hash = "0f".repeat(32);
    let flip = "FAIL [a recovery requested a flip with no volume lost] at 1 requests";
    for (name, credit) in [("stall", "pass"), ("foreign", flip), ("cycles", "pass")] {
        assert_eq!(
            valued(name, &format!("{credit}; digest {hash}")),
            Vec::<String>::new(),
            "{name}"
        );
    }
    let refused = [
        (
            "stall",
            "FAIL [a rule that failed] at 1 requests",
            "the lane's process reports credit FAIL [a rule that failed] at 1 requests for stall root 1, the row requires pass",
        ),
        (
            "stall",
            "inconclusive [a reason]",
            "the lane's process reports credit inconclusive [a reason] for stall root 1, the row requires pass",
        ),
        (
            "stall",
            "unrun [a hostile profile earns no credit]",
            "the lane's process reports credit unrun [a hostile profile earns no credit] for stall root 1, the row requires pass",
        ),
        (
            "foreign",
            "pass",
            "the lane's process reports credit pass for foreign root 1, the row requires FAIL [a recovery requested a flip with no volume lost] at 1 requests",
        ),
        (
            "foreign",
            "FAIL [a recovery requested a flip with no volume lost] at 2 requests",
            "the lane's process reports credit FAIL [a recovery requested a flip with no volume lost] at 2 requests for foreign root 1, the row requires FAIL [a recovery requested a flip with no volume lost] at 1 requests",
        ),
        (
            "cycles",
            "unrun [a hostile profile earns no credit]",
            "the lane's process reports credit unrun [a hostile profile earns no credit] for cycles root 1, the row requires pass",
        ),
    ];
    for (name, credit, reason) in refused {
        assert_eq!(
            valued(name, &format!("{credit}; digest {hash}")),
            [reason],
            "{name} in {credit}"
        );
    }
    // The digest row of `foreign` reads the entry where no run line of `foreign` did, and an entry
    // without `credit` is the fault it is for a run line.
    let (mut row, mut lines) = fleet_sample();
    let run = Text::from("fleet: scenario foreign root ");
    lines.retain(|line| !line.starts_with(&run));
    let Value::Object(object) = &mut row else {
        panic!("the row is an object");
    };
    let Some(Value::Object(hostile)) = object.get_mut("hostile") else {
        panic!("the hostile table");
    };
    let Some(Value::Object(foreign)) = hostile.get_mut("foreign") else {
        panic!("the foreign entry");
    };
    foreign.remove("credit");
    match crate::selector::fleet_scenarios::tests::judged_lines(&row, &lines) {
        Err(crate::selector::Error::Fault(sentence)) => assert_eq!(
            sentence.to_string(),
            "the judge cannot read `credit` of the hostile entry foreign: it is absent"
        ),
        other => panic!("a fault, not {other:?}"),
    }
}

#[test]
fn an_empty_or_mixed_sample_list_is_no_sample_list() {
    let document = crate::json::parse(
        r#"{"rows": {"empty": [], "mixed": ["a line", 7], "whole": ["a line"]}}"#,
    )
    .expect("JSON");
    assert_eq!(super::stored_in(&document, "empty"), None);
    assert_eq!(super::stored_in(&document, "mixed"), None);
    assert_eq!(super::stored_in(&document, "absent"), None);
    assert_eq!(
        super::stored_in(&document, "whole"),
        Some(vec![Text::from("a line")])
    );
}

#[test]
fn a_fleet_scenario_whose_situations_are_a_count_is_refused() {
    let row = crate::json::parse(
        r#"{"id": "fleet-scenarios", "members": ["a root 1", "b root 1"],
            "judged": [{"scenarios": ["a", "b"], "situations": 2, "verdicts": []}]}"#,
    )
    .expect("JSON");
    let refused = scenario_lines(&row).expect_err("a count names no situation");
    assert_eq!(
        refused.to_string(),
        "a fleet scenario's situations are no list of names"
    );
}

#[test]
fn samples_of_a_lane_that_is_no_test_lane_names_the_option() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let args: Vec<std::ffi::OsString> = ["samples", "--lane", "nowhere"]
        .iter()
        .map(Into::into)
        .collect();
    let code = crate::selector::serve(&top(), &args, &mut out, &mut err);
    assert_eq!(code, 2);
    assert!(out.is_empty());
    assert_eq!(
        String::from_utf8(err).expect("UTF-8"),
        "select-tests: --lane needs a test lane; 'nowhere' is not one\n"
    );
}

#[test]
fn the_checkout_s_qemu_and_sweep_entries_hold_the_guest_case_and_the_weak_memory_kernels() {
    let inventory = declared();
    let qemu = super::at(&inventory, &["qemu"]).expect("the qemu entry");
    assert_eq!(
        (
            super::at(qemu, &["crate"]).and_then(super::string),
            super::at(qemu, &["target"]).and_then(super::string),
        ),
        (Some("kestrike".to_owned()), Some("kestrike".to_owned()))
    );
    assert_eq!(
        crate::selector::check::names(qemu, &["tests"]),
        [crate::guest_binder::TEST]
    );
    let ignored =
        crate::selector::check::names(&inventory, &["ordinary", "kestrike", "ignored", "kestrike"]);
    assert!(ignored.iter().any(|name| name == crate::guest_binder::TEST));
    let sweep = super::at(&inventory, &["miri_sweep"]).expect("the sweep entry");
    assert_eq!(
        super::at(sweep, &["seeds"]).map(crate::json::line),
        Some("64".to_owned())
    );
    let kernels = crate::selector::check::names(sweep, &["tests"]);
    assert_eq!(kernels.len(), 6, "{kernels:?}");
    assert!(
        kernels
            .iter()
            .all(|kernel| kernel.starts_with("storage::weak_memory_tests::miri_weak_memory_")),
        "{kernels:?}"
    );
}

fn long_run(inventory: &Value) -> super::LaneRun {
    let lane = test_lanes(inventory)
        .into_iter()
        .find(|(name, _)| **name == "long-run")
        .map(|(_, lane)| lane)
        .expect("the long-run lane");
    let all = samples(inventory).expect("every row has sample lines");
    super::lane_run(&top(), inventory, lane, &all, None).expect("the sample run is built")
}

fn required_tests(inventory: &mut Value) -> &mut Vec<Value> {
    let mut value = inventory;
    for key in ["ordinary", "kestrike", "required", "sim_worker", "tests"] {
        value = match value {
            Value::Object(object) => object.get_mut(key).expect("the entry stands"),
            other => panic!("{other:?} is no object"),
        };
    }
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no list"),
    }
}

#[test]
fn a_required_test_with_no_utf_8_spelling_stands_in_the_sample_listing() {
    for surrogate in [None, Some(0xdcff)] {
        let mut inventory = declared();
        let tests = required_tests(&mut inventory);
        let Value::String(first) = &tests[0] else {
            panic!("a test name");
        };
        let codes = first.code_points().chain(surrogate);
        let named = Text::from_code_points(codes).expect("code points of a text");
        tests[0] = Value::String(named.clone());
        let listed = long_run(&inventory).listed;
        assert_eq!(
            listed.iter().filter(|name| **name == named).count(),
            1,
            "{surrogate:?}: {listed:?}"
        );
    }
}

#[test]
fn a_name_listed_twice_stands_once_in_the_sample_listing_at_its_first_place() {
    let plain = long_run(&declared());
    let ignored = plain
        .ignored
        .first()
        .expect("the lane's target has ignores")
        .clone();
    assert_eq!(
        plain.listed.iter().filter(|name| **name == ignored).count(),
        1
    );
    let mut inventory = declared();
    required_tests(&mut inventory).insert(0, Value::String(ignored.clone()));
    let listed = long_run(&inventory).listed;
    assert_eq!(
        listed.iter().filter(|name| **name == ignored).count(),
        1,
        "{listed:?}"
    );
    assert_eq!(listed[0], ignored);
    assert_eq!(listed.len(), plain.listed.len());
}

#[test]
fn an_ignore_with_no_utf_8_spelling_stands_once_in_each_array_of_the_lane_s_document() {
    let mut inventory = declared();
    let name = Text::from("long-run");
    let lane = test_lanes(&inventory)
        .into_iter()
        .find(|(held, _)| **held == name)
        .map(|(_, lane)| lane.clone())
        .expect("the long-run lane");
    let krate = super::at(&lane, &["crate"]).and_then(super::string);
    let target = super::at(&lane, &["target"]).and_then(super::string);
    let (krate, target) = (krate.expect("a crate"), target.expect("a target"));
    let codes = "tests::ignored_".chars().map(u32::from).chain([0xdcff]);
    let named = Value::String(Text::from_code_points(codes).expect("code points of a text"));
    let mut value = &mut inventory;
    for key in ["ordinary", krate.as_str(), "ignored", target.as_str()] {
        value = match value {
            Value::Object(object) => object.get_mut(key).expect("the entry stands"),
            other => panic!("{other:?} is no object"),
        };
    }
    let Value::Array(ignores) = value else {
        panic!("{value:?} is no list");
    };
    ignores.push(named.clone());
    let document = super::lane_document(&top(), &inventory, &name, &[]).expect("the document");
    let read = crate::json::parse(&crate::json::line(&document)).expect("the line parses");
    for key in ["listed", "ignored"] {
        let Some(Value::Array(items)) = super::at(&read, &[key]) else {
            panic!("{key} is no list");
        };
        let count = items.iter().filter(|item| **item == named).count();
        assert_eq!(count, 1, "{key}: {items:?}");
    }
}

const SWEEP_TEST: &str = "fleet::every_scenario_passes_on_roots_1_to_16";
const DIGEST_TEST: &str = "fleet::every_scenario_reports_its_root_1_digest";
const UNLABELLED: &str = "fleet: scenario-digest ";

/// The judge names the two tests of the row as the checkout's inventory does, in the row's order.
#[test]
fn the_checkout_s_row_names_the_sweep_and_the_digest_case_the_judge_reads() {
    use crate::selector::fleet_scenarios::{DIGEST_CASE, SWEEP};
    assert_eq!([SWEEP, DIGEST_CASE], [SWEEP_TEST, DIGEST_TEST]);
    let (row, _) = fleet_sample();
    let tests = super::text_list(super::at(&row, &["tests"]));
    assert_eq!(tests, [SWEEP_TEST, DIGEST_TEST].map(Text::from));
}

/// The long-run lane of the checkout's inventory.
fn long_run_lane(inventory: &Value) -> &Value {
    let lanes = test_lanes(inventory).into_iter();
    let (_, lane) = lanes
        .into_iter()
        .find(|(name, _)| **name == "long-run")
        .expect("the long-run lane");
    lane
}

/// The run of a target whose harness prints each case's lines ahead of its outcome: `outcomes` between
/// the target's header and a passing summary. The summary counts the lines `test NAME ... ok` of
/// `outcomes` and no other outcome.
fn harness_run(outcomes: &str) -> Text {
    let ran = outcomes
        .lines()
        .filter(|line| line.starts_with("test ") && line.ends_with(" ... ok"))
        .count();
    Text::from(format!(
        "     Running src/worker.rs (target/debug/deps/sim_worker-0123abcd)\n\nrunning {ran} tests\n{outcomes}\ntest result: ok. {ran} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.79s\n"
    ))
}

/// The verdict of the `fleet-scenarios` row of `lane` on the run `text`: whether the row is credited,
/// and its reasons.
fn fleet_verdict(lane: &Value, text: &Text) -> (bool, Vec<String>) {
    let summaries = crate::selector::parse_summaries(text).expect("the run's summaries read");
    let verdicts = crate::selector::judge_rows(&top(), lane, text, &summaries);
    let verdicts = verdicts.expect("the rows are judged");
    let verdict = verdicts
        .iter()
        .find(|verdict| super::row_id(verdict) == "fleet-scenarios")
        .expect("the row's verdict");
    let credited = matches!(super::at(verdict, &["credited"]), Some(Value::Bool(true)));
    let reasons = super::text_list(super::at(verdict, &["reasons"]));
    (credited, reasons.iter().map(ToString::to_string).collect())
}

/// The lines of each of the row's two tests in the run `text`, joined in the row's order, as the rules
/// that every row holds search them.
fn joined(text: &Text) -> Vec<Text> {
    let outputs = crate::selector::test_outputs(text, true).expect("the run's outputs read");
    let lines_of = |test: &str| {
        let found = outputs.iter().find(|(name, _)| *name == test);
        found.map(|(_, lines)| lines.clone()).unwrap_or_default()
    };
    [lines_of(SWEEP_TEST), lines_of(DIGEST_TEST)].concat()
}

/// The scenario a digest row names.
fn digest_scenario(row: &Text) -> String {
    let row = row.to_string();
    let (_, rest) = row.split_once("scenario-digest ").expect("a digest row");
    let (name, _) = rest.split_once(" root ").expect("the row's root");
    name.to_owned()
}

/// A run of the row's two tests alone, each with its own lines ahead of its outcome.
fn two_tests(swept: &[Text], own: &[Text]) -> Text {
    let mut outcomes = String::new();
    for (test, lines) in [(SWEEP_TEST, swept), (DIGEST_TEST, own)] {
        outcomes.extend(lines.iter().map(|line| format!("{line}\n")));
        outcomes.push_str(&format!("test {test} ... ok\n"));
    }
    harness_run(&outcomes)
}

/// A digest row that the lane's own process prints counts from the digest case alone, and the digests
/// line from the sweep alone. A run that moves the digest case's first row to the end of the sweep's
/// output, or the sweep's last line, the digests line, to the front of the digest case's, keeps both
/// outcomes `ok` and the row's joined lines as they were, so the witnesses and the member expression
/// hold. The judge refuses each: it reads every line from the test that printed it.
#[test]
fn a_line_moved_between_the_row_s_two_tests_is_refused_though_the_joined_lines_stand() {
    let inventory = declared();
    let (row, lines) = fleet_sample();
    let Value::Object(lane) = long_run_lane(&inventory) else {
        panic!("the lane is an object");
    };
    let mut lane = lane.clone();
    lane.insert("rows", Value::Array(vec![row]));
    let lane = Value::Object(lane);
    let unlabelled = Text::from(UNLABELLED);
    let (own, swept): (Vec<Text>, Vec<Text>) = lines
        .into_iter()
        .partition(|line| line.starts_with(&unlabelled));
    assert_eq!(own.len(), 126);
    let placed = two_tests(&swept, &own);
    assert_eq!(fleet_verdict(&lane, &placed), (true, Vec::new()));

    let mut longer = swept.clone();
    longer.push(own[0].clone());
    let row_moved = two_tests(&longer, &own[1..]);
    assert_eq!(joined(&row_moved), joined(&placed));
    assert_eq!(
        fleet_verdict(&lane, &row_moved),
        (
            false,
            vec![
                format!(
                    "the lane's process reports no digest row of {} root 1",
                    digest_scenario(&own[0])
                ),
                format!("{SWEEP_TEST} prints 1 lines that {DIGEST_TEST} prints"),
            ]
        )
    );

    let (closing, shorter) = swept.split_last().expect("the sweep's lines");
    assert!(
        closing
            .to_string()
            .ends_with(" reported alike by two fresh processes")
    );
    let mut fronted = vec![closing.clone()];
    fronted.extend(own.iter().cloned());
    let line_moved = two_tests(shorter, &fronted);
    assert_eq!(joined(&line_moved), joined(&placed));
    assert_eq!(
        fleet_verdict(&lane, &line_moved),
        (
            false,
            vec![format!(
                "{DIGEST_TEST} prints 1 lines that {SWEEP_TEST} prints"
            )]
        )
    );
}

/// The sample run of the long-run lane files each line of the fleet's scenarios under the test that
/// prints it: the digest rows with no label under the digest case, and the run lines, the count line,
/// the situations line, the rows under a label and the digests line under the sweep. The judge credits
/// that run, and refuses the run that differs from it by one digest row that stands ahead of the sweep's
/// outcome line in place of behind it.
#[test]
fn the_sample_run_files_each_fleet_line_under_its_test_and_one_row_moved_is_refused() {
    let inventory = declared();
    let lane = long_run_lane(&inventory);
    let sample = long_run(&inventory);
    let text = harness_run(&sample.outcomes);
    let outputs = crate::selector::test_outputs(&text, true).expect("the sample's outputs read");
    let lines_of = |test: &str| {
        let found = outputs.iter().find(|(name, _)| *name == test);
        found.map(|(_, lines)| lines.clone()).expect("the test ran")
    };
    let starts = |line: &Text, start: &str| line.starts_with(&Text::from(start));
    let (swept, own) = (lines_of(SWEEP_TEST), lines_of(DIGEST_TEST));
    assert_eq!(own.len(), 126);
    assert!(own.iter().all(|line| starts(line, UNLABELLED)));
    let count = |start: &str| swept.iter().filter(|line| starts(line, start)).count();
    assert_eq!(count(UNLABELLED), 0);
    assert_eq!(count("fleet: process "), 2 * 126);
    assert_eq!(count("fleet: scenario "), 2000);
    assert_eq!(count("fleet: scenarios: "), 1);
    assert_eq!(count("fleet: situations reached: "), 1);
    assert_eq!(swept.len(), 2000 + 2 + 2 * 126 + 1);
    assert_eq!(fleet_verdict(lane, &text), (true, Vec::new()));

    let outcome = format!("test {SWEEP_TEST} ... ok");
    let mut lines: Vec<&str> = sample.outcomes.lines().collect();
    let at = lines
        .iter()
        .position(|line| *line == outcome)
        .expect("the sweep's outcome line");
    assert_eq!(lines[at + 1], own[0].to_string());
    lines.swap(at, at + 1);
    let moved = harness_run(&format!("{}\n", lines.join("\n")));
    assert_eq!(joined(&moved), joined(&text));
    assert_eq!(
        fleet_verdict(lane, &moved),
        (
            false,
            vec![
                format!(
                    "the lane's process reports no digest row of {} root 1",
                    digest_scenario(&own[0])
                ),
                format!("{SWEEP_TEST} prints 1 lines that {DIGEST_TEST} prints"),
            ]
        )
    );
}

/// The row's member expression takes a run line's bracketed field in the form the judge reads and in
/// no other: no name, or names joined by a comma and a blank. A line whose field reads `[a,b]` or
/// `[, ]` is outside the judge's form, and the member expression takes no such line, so the member
/// of that run is skipped. The judge's reasons follow that one of the members.
#[test]
fn the_member_expression_takes_the_bracketed_field_in_the_judge_s_form_alone() {
    let inventory = declared();
    let lane = long_run_lane(&inventory);
    let (_, sample) = fleet_sample();
    let names = ["handoff-committed", "target-lineage-served"];
    let counts: Vec<u32> = situation_items(&sample)
        .into_iter()
        .filter(|(name, _)| names.contains(&name.as_str()))
        .map(|(_, count)| count)
        .collect();
    assert_eq!(counts.len(), 2);
    let unlabelled = Text::from(UNLABELLED);
    for field in ["handoff-committed,target-lineage-served", ", "] {
        let mut lines = sample.clone();
        name_run(&mut lines, "handoff", 2, &[field]);
        let (own, swept): (Vec<Text>, Vec<Text>) = lines
            .into_iter()
            .partition(|line| line.starts_with(&unlabelled));
        let mut expected = vec![
            "skipped members ['handoff root 2']".to_owned(),
            "1 scenario lines are outside the run line's form".to_owned(),
            "the count line names 1920 legal and 80 hostile runs, the lines 1919 and 80".to_owned(),
        ];
        for (name, count) in names.iter().zip(&counts) {
            expected.push(format!(
                "the situations line counts {count} of {name}, {} runs reach it",
                count - 1
            ));
        }
        assert_eq!(
            fleet_verdict(lane, &two_tests(&swept, &own)),
            (false, expected),
            "[{field}]"
        );
    }
}

/// `text` as a form of the member expression writes a text of the row's tables: with a backslash
/// ahead of each of `. [ ] { }`, which the matcher reads as that character.
///
/// # Panics
///
/// For a text that holds another character of the matcher's grammar, which no form writes.
fn escaped(text: &Text) -> String {
    let mut written = String::new();
    for code in text.to_string().chars() {
        match code {
            '.' | '[' | ']' | '{' | '}' => written.extend(['\\', code]),
            '\\' | '^' | '$' | '(' | ')' | '|' | '*' | '+' | '?' => {
                panic!("the table's text {text} holds {code}, which no form writes")
            }
            code => written.push(code),
        }
    }
    written
}

/// One alternative, or a group of several.
fn alternation(items: &[String]) -> String {
    match items {
        [one] => one.clone(),
        items => format!("(?:{})", items.join("|")),
    }
}

/// The form of one group of `judged` or of one entry of `hostile`: the names, ` root ` and the
/// digits of the members of those names, and a lookahead that holds the profile, each verdict with
/// its word in the table's order, the credit, the two counts, the situations and the identity. The
/// situations stand free of their order, as the judge holds them: no name, the one name, or for more
/// one lookahead a name, which holds the name as a whole item of the bracketed field, ahead of as
/// many items as the list holds.
///
/// # Panics
///
/// For names whose members differ in their roots, which one form does not write.
fn form(
    members: &[Text],
    names: &[Text],
    profile: &str,
    verdicts: &[String],
    credit: &str,
    situations: &[Text],
) -> String {
    let roots_of = |name: &Text| -> Vec<String> {
        let start = format!("{name} root ");
        let roots = members.iter().map(ToString::to_string);
        roots
            .filter_map(|member| member.strip_prefix(&start).map(str::to_owned))
            .collect()
    };
    let roots = roots_of(&names[0]);
    for name in names {
        assert_eq!(roots_of(name), roots, "{name}");
    }
    let named: Vec<String> = situations.iter().map(escaped).collect();
    let field = match named.as_slice() {
        [] => r"\[\]".to_owned(),
        [one] => format!(r"\[{one}\]"),
        names => {
            let each: String = names
                .iter()
                .map(|name| format!(r"(?=(?:[a-z0-9-]+, )*{name}(?:, [a-z0-9-]+)*\])"))
                .collect();
            let more = names.len() - 1;
            format!(r"\[{each}[a-z0-9-]+(?:, [a-z0-9-]+){{{more}}}\]")
        }
    };
    let names: Vec<String> = names.iter().map(escaped).collect();
    let count = situations.len();
    format!(
        "{} root {}(?= profile {profile}: {}; credit {credit}; situations {count} of {count} {field}; identity [0-9a-f]{{16}}$)",
        alternation(&names),
        alternation(&roots),
        verdicts.join("; "),
    )
}

/// The member expression that the tables of `row`, the `fleet-scenarios` row, give: one form for
/// each group of `judged`, in the table's order, behind a lookahead that leaves out the names of the
/// `hostile` table, which the fleet's own case reads from the text, and one form for each entry of
/// `hostile`. A group's line stands under profile `legal`, with each verdict of the group passed and
/// with credit `pass`. An entry's line stands under the entry's profile and credit, with each verdict
/// passed but the one that [`FAILED`](super::FAILED) names for the entry, which carries the credit.
fn member_of_the_tables(row: &Value) -> String {
    let members = super::text_list(super::at(row, &["members"]));
    let Some(Value::Array(groups)) = super::at(row, &["judged"]) else {
        panic!("the judged table");
    };
    let Some(Value::Object(hostile)) = super::at(row, &["hostile"]) else {
        panic!("the hostile table");
    };
    let listed = |holder: &Value, key: &str| super::text_list(super::at(holder, &[key]));
    let legal: Vec<String> = groups
        .iter()
        .map(|group| {
            let verdicts: Vec<String> = listed(group, "verdicts")
                .iter()
                .map(|verdict| format!("{} pass", escaped(verdict)))
                .collect();
            let names = listed(group, "scenarios");
            let situations = listed(group, "situations");
            form(&members, &names, "legal", &verdicts, "pass", &situations)
        })
        .collect();
    let text_of = |entry: &Value, key: &str| match super::at(entry, &[key]) {
        Some(Value::String(text)) => escaped(text),
        other => panic!("the entry's {key}, not {other:?}"),
    };
    let mut excluded = Vec::new();
    let mut unpassed = Vec::new();
    for (name, entry) in hostile.iter() {
        let credit = text_of(entry, "credit");
        let (failed_of, failed) = super::FAILED;
        let fails = *name == failed_of;
        assert_eq!(fails, credit.starts_with("FAIL "), "{name}");
        let verdicts: Vec<String> = listed(entry, "verdicts")
            .iter()
            .map(|verdict| match fails && *verdict == failed {
                true => format!("{} {credit}", escaped(verdict)),
                false => format!("{} pass", escaped(verdict)),
            })
            .collect();
        assert_eq!(
            verdicts
                .iter()
                .filter(|verdict| !verdict.ends_with(" pass"))
                .count(),
            usize::from(fails),
            "{name}"
        );
        let profile = text_of(entry, "profile");
        let situations = listed(entry, "situations");
        let names = [name.clone()];
        unpassed.push(form(
            &members,
            &names,
            &profile,
            &verdicts,
            &credit,
            &situations,
        ));
        excluded.push(escaped(name));
    }
    format!(
        "^fleet: scenario ((?!(?:{}) root )(?:{})|{})",
        excluded.join("|"),
        legal.join("|"),
        unpassed.join("|")
    )
}

/// The row's member expression is the text its own tables give: the committed `member` equals
/// [`member_of_the_tables`] of the committed `judged`, `hostile` and `members`. It holds one form
/// for each of the 63 groups and of the 5 entries, and no alternative that takes another line.
#[test]
fn the_member_expression_is_the_text_the_row_s_tables_give() {
    let (row, _) = fleet_sample();
    let Some(Value::String(member)) = super::at(&row, &["member"]) else {
        panic!("the member expression");
    };
    let formed = member_of_the_tables(&row);
    assert_eq!(member.to_string(), formed);
    assert_eq!(formed.matches("; identity [0-9a-f]{16}$)").count(), 63 + 5);
    assert!(!formed.contains(r"\S"));
}

/// The member expression takes each member line of the row's sample run, which stands in the
/// tables' own words, as its member: the search of each of the 2,000 run lines ends inside the
/// matcher's bound of steps with group 1 on the scenario and the root, and the names it takes are
/// the row's members, each once and in their order.
#[test]
fn the_member_expression_takes_each_member_line_of_the_sample_run_inside_the_bound() {
    let (row, lines) = fleet_sample();
    let Some(Value::String(member)) = super::at(&row, &["member"]) else {
        panic!("the member expression");
    };
    let pattern = member.to_str().expect("an expression of scalar values");
    let pattern = crate::selector::Pattern::compile(pattern).expect("the expression compiles");
    let start = Text::from("fleet: scenario ");
    let mut taken = Vec::new();
    for line in lines.iter().filter(|line| line.starts_with(&start)) {
        let line = line.to_str().expect("a line of scalar values");
        let found = pattern.search(line).expect("a search inside the bound");
        let found = found.unwrap_or_else(|| panic!("the expression takes {line}"));
        match found.group() {
            crate::selector::Group::Set { text, .. } => taken.push(Text::from(text.as_str())),
            other => panic!("group 1 of {line}, not {other:?}"),
        }
    }
    assert_eq!(taken.len(), 2000);
    assert_eq!(taken, super::text_list(super::at(&row, &["members"])));
}

/// A run line on which the member expression's search passes the matcher's bound of steps is
/// credited by no rule: the judge gives a fault that names the expression and the bound, and no
/// verdict. The line is one of `zone-paused`, which requires six situations: its bracketed field
/// names five of the six and then one name 400,000 times, so each of the form's lookaheads walks the
/// whole field and the search passes the bound before the sixth fails.
#[test]
fn a_run_line_whose_search_passes_the_matcher_s_bound_is_a_fault_and_no_verdict() {
    let (lane, mut swept, own) = scenarios_lane();
    let start = Text::from("fleet: scenario zone-paused root 1 ");
    let at = swept.iter().position(|line| line.starts_with(&start));
    let at = at.expect("the run line");
    let [front, observed, identity] = run_parts(&swept[at]);
    let (counts, names) = observed.split_once(" [").expect("the names");
    let names: Vec<&str> = names.trim_end_matches(']').split(", ").collect();
    assert_eq!(names.len(), 6);
    let mut field = names[..5].join(", ");
    field.push_str(&", a".repeat(400_000));
    swept[at] = Text::from(format!(
        "{front}; situations {counts} [{field}]; identity {identity}"
    ));
    let text = two_tests(&swept, &own);
    let summaries = crate::selector::parse_summaries(&text).expect("the run's summaries read");
    let judged = crate::selector::judge_rows(&top(), &lane, &text, &summaries);
    let Err(crate::selector::Error::Fault(sentence)) = judged else {
        panic!("a fault, not {judged:?}");
    };
    let sentence = sentence.to_string();
    assert!(
        sentence.starts_with(
            "the judge cannot search with the pattern '^fleet: scenario ((?!(?:foreign|"
        ),
        "{}",
        &sentence[..80]
    );
    let bound = crate::selector::MAX_STEPS;
    assert!(
        sentence.ends_with(&format!(": the search took more than {bound} steps")),
        "{}",
        &sentence[sentence.len() - 80..]
    );
}

/// The run of the row's two tests in which `change` has edited the sweep's lines: whether the row is
/// credited, and its reasons.
fn swept_verdict(change: impl FnOnce(&mut Vec<Text>)) -> (bool, Vec<String>) {
    let (lane, mut swept, own) = scenarios_lane();
    change(&mut swept);
    fleet_verdict(&lane, &two_tests(&swept, &own))
}

/// Writes `new` in place of `old` in the run line of `scenario` on `root`.
fn rewrite_run(lines: &mut [Text], scenario: &str, root: u32, old: &str, new: &str) {
    let start = Text::from(format!("fleet: scenario {scenario} root {root} "));
    let found = lines.iter().position(|line| line.starts_with(&start));
    let at = found.expect("the run line");
    let line = lines[at].to_string();
    assert!(line.contains(old), "{line} holds {old}");
    lines[at] = Text::from(line.replacen(old, new, 1));
}

/// The member expression takes a legal entry's line, a hostile entry's line and no other line that
/// begins as a run line, and each such other line turns the run away by a reason of the judge: the
/// member whose line it stands for is skipped, or the fleet judge refuses the line, or both. Each
/// run below is the row's sample run with one line changed, added or moved.
#[test]
fn a_line_that_begins_as_a_run_line_and_is_no_member_s_line_turns_the_run_away() {
    let skipped = |member: &str| format!("skipped members ['{member}']");
    let refused = |reasons: &[String]| (false, reasons.to_vec());
    // The foreign registrant's failure at another count of requests than its entry's credit.
    let requests = swept_verdict(|lines| {
        for _ in 0..2 {
            rewrite_run(lines, "foreign", 1, "at 1 requests", "at 2 requests");
        }
    });
    let flip = "FAIL [a recovery requested a flip with no volume lost]";
    assert_eq!(
        requests,
        refused(&[
            skipped("foreign root 1"),
            format!(
                "foreign root 1 ends in credit {flip} at 2 requests under hostile:foreign-registrant, not its required outcome"
            ),
        ])
    );
    // The foreign registrant's failure on another verdict than the one its workspace test asserts.
    let verdict = swept_verdict(|lines| {
        let failed = format!("volume kept {flip} at 1 requests; retained set pass");
        let moved = format!("volume kept pass; retained set {flip} at 1 requests");
        rewrite_run(lines, "foreign", 1, &failed, &moved);
    });
    assert_eq!(verdict, refused(&[skipped("foreign root 1")]));
    // A store-kill run with a verdict that did not pass.
    let unrun = swept_verdict(|lines| {
        rewrite_run(
            lines,
            "page-regressed",
            1,
            "volume kept pass",
            "volume kept unrun [why]",
        );
    });
    assert_eq!(unrun, refused(&[skipped("page-regressed root 1")]));
    // A legal run with two verdicts in each other's places.
    let order = swept_verdict(|lines| {
        let (first, second) = ("one owner per tenure pass", "retained set pass");
        rewrite_run(
            lines,
            "handoff",
            2,
            &format!("{first}; {second}"),
            &format!("{second}; {first}"),
        );
    });
    assert_eq!(
        order,
        refused(&[
            skipped("handoff root 2"),
            "handoff root 2 judges ['retained set', 'one owner per tenure', 'settle or blocker', 'host share'] of 2 situations, the row ['one owner per tenure', 'retained set', 'settle or blocker', 'host share'] of 2".to_owned(),
        ])
    );
    // A legal run that ends in another credit than pass.
    let credit = swept_verdict(|lines| {
        rewrite_run(
            lines,
            "handoff",
            2,
            "credit pass",
            "credit inconclusive [why]",
        );
    });
    assert_eq!(credit, refused(&[skipped("handoff root 2")]));
    // A root in other digits than its member's.
    let root = swept_verdict(|lines| rewrite_run(lines, "handoff", 2, "root 2 ", "root 02 "));
    assert_eq!(root, refused(&[skipped("handoff root 2")]));
    // A legal run of a scenario that no group names, beside every member's line.
    let unnamed = swept_verdict(|lines| {
        lines.insert(0, Text::from("fleet: scenario nosuch root 1 profile legal: one owner per tenure pass; credit pass; situations 0 of 0 []; identity f1f1f1f1f1f1f1f1"));
    });
    assert_eq!(
        unnamed,
        refused(&[
            "nosuch root 1 is no legal scenario of the row".to_owned(),
            "the count line names 1920 legal and 80 hostile runs, the lines 1921 and 80".to_owned(),
        ])
    );
    // A line that begins as a run line and holds no run line's form, beside every member's line.
    let formless = swept_verdict(|lines| lines.insert(0, Text::from("fleet: scenario handoff")));
    assert_eq!(
        formless,
        refused(&["1 scenario lines are outside the run line's form".to_owned()])
    );
    // A hostile entry's name under the legal profile, which the list ahead of the legal forms and
    // the groups' names both leave out.
    let legal = swept_verdict(|lines| {
        let start = Text::from("fleet: scenario foreign root 1 ");
        let at = lines.iter().position(|line| line.starts_with(&start));
        lines[at.expect("the run line")] = Text::from(
            "fleet: scenario foreign root 1 profile legal: one owner per tenure pass; credit pass; situations 1 of 1 [retirement-requested]; identity f1f1f1f1f1f1f1f1",
        );
    });
    assert_eq!(
        legal,
        refused(&[
            skipped("foreign root 1"),
            "foreign root 1 is no legal scenario of the row".to_owned(),
            "the count line names 1920 legal and 80 hostile runs, the lines 1921 and 79".to_owned(),
            "79 hostile runs, [] among those repeated or outside roots 1 to 16, where the row's hostile scenarios need 80".to_owned(),
        ])
    );
    // A legal entry's line under a hostile profile.
    let hostile = swept_verdict(|lines| {
        rewrite_run(
            lines,
            "handoff",
            2,
            "profile legal",
            "profile hostile:store-kill",
        );
    });
    assert_eq!(
        hostile,
        refused(&[
            skipped("handoff root 2"),
            "handoff root 2 ends in credit pass under hostile:store-kill, not its required outcome".to_owned(),
            "the count line names 1920 legal and 80 hostile runs, the lines 1919 and 81".to_owned(),
            "81 hostile runs, [('handoff', 2)] among those repeated or outside roots 1 to 16, where the row's hostile scenarios need 80".to_owned(),
        ])
    );
    // The counts of the situations line, which the rows below move.
    let (_, sample) = fleet_sample();
    let counted = |name: &str, runs: i64| {
        let items = situation_items(&sample);
        let (_, count) = items
            .iter()
            .find(|(held, _)| held == name)
            .expect("the name");
        let reached = i64::from(*count) + runs;
        format!("the situations line counts {count} of {name}, {reached} runs reach it")
    };
    // A run that reached fewer situations than its scenario requires.
    let fewer = swept_verdict(|lines| {
        let all = "situations 2 of 2 [handoff-committed, target-lineage-served]";
        rewrite_run(
            lines,
            "handoff",
            2,
            all,
            "situations 1 of 2 [handoff-committed]",
        );
    });
    assert_eq!(
        fewer,
        refused(&[
            skipped("handoff root 2"),
            "handoff root 2 reached 1 of 2 situations".to_owned(),
            counted("target-lineage-served", -1),
        ])
    );
    // A run that names one of its situations twice in the place of the other.
    let twice = swept_verdict(|lines| {
        name_run(
            lines,
            "handoff",
            2,
            &["handoff-committed", "handoff-committed"],
        );
    });
    assert_eq!(
        twice,
        refused(&[
            skipped("handoff root 2"),
            "handoff root 2 reaches ['handoff-committed', 'handoff-committed'], the row names ['handoff-committed', 'target-lineage-served'] for its scenario".to_owned(),
            counted("handoff-committed", 1),
            counted("target-lineage-served", -1),
        ])
    );
    // A member's line once more, and a line of its form on a root that no member has.
    let repeated = swept_verdict(|lines| {
        let start = Text::from("fleet: scenario restarts-six root 1 ");
        let line = lines.iter().find(|line| line.starts_with(&start));
        let line = line.expect("the run line").clone();
        lines.insert(0, line);
    });
    let one_more = "the count line names 1920 legal and 80 hostile runs, the lines 1921 and 80";
    assert_eq!(
        repeated,
        refused(&[
            "repeated members ['restarts-six root 1']".to_owned(),
            one_more.to_owned(),
        ])
    );
    let rootless = swept_verdict(|lines| {
        let start = Text::from("fleet: scenario restarts-six root 1 ");
        let line = lines.iter().find(|line| line.starts_with(&start));
        let line = line.expect("the run line").to_string();
        lines.insert(0, Text::from(line.replacen("root 1 ", "root 17 ", 1)));
    });
    assert_eq!(rootless, refused(&[one_more.to_owned()]));
    // A member's line in the output of the digest case: the expression takes it, since the member
    // rule searches the joined lines of the row's tests, and the fleet judge refuses its printer.
    let (lane, mut swept, mut own) = scenarios_lane();
    let start = Text::from("fleet: scenario restarts-six root 1 ");
    let at = swept.iter().position(|line| line.starts_with(&start));
    own.insert(0, swept.remove(at.expect("the run line")));
    assert_eq!(
        fleet_verdict(&lane, &two_tests(&swept, &own)),
        refused(&[
            "the count line names 1920 legal and 80 hostile runs, the lines 1919 and 80".to_owned(),
            format!("{DIGEST_TEST} prints 1 lines that {SWEEP_TEST} prints"),
        ])
    );
    // The names of a run's situations in another order are the member's line: the judge holds no
    // order, and neither does the expression.
    let reordered = swept_verdict(|lines| {
        name_run(
            lines,
            "handoff",
            2,
            &["target-lineage-served", "handoff-committed"],
        );
    });
    assert_eq!(reordered, (true, Vec::new()));
}

/// The verdict of the row `id` of `lane` on the run `text`: whether the row is credited, and its
/// reasons.
fn row_verdict(lane: &Value, id: &str, text: &Text) -> (bool, Vec<String>) {
    let summaries = crate::selector::parse_summaries(text).expect("the run's summaries read");
    let verdicts = crate::selector::judge_rows(&top(), lane, text, &summaries);
    let verdicts = verdicts.expect("the rows are judged");
    let verdict = verdicts
        .iter()
        .find(|verdict| super::row_id(verdict) == id)
        .expect("the row's verdict");
    let credited = matches!(super::at(verdict, &["credited"]), Some(Value::Bool(true)));
    let reasons = super::text_list(super::at(verdict, &["reasons"]));
    (credited, reasons.iter().map(ToString::to_string).collect())
}

/// A test of a run with the lines it printed.
type Case = (Text, Vec<Text>);

/// The run of the target under `header` that executed `cases` in order and passed each. A case's
/// lines stand behind its start line and ahead of a lone `ok` under libtest, and ahead of its
/// outcome line under a harness of the target's own.
fn lane_text(header: &str, cases: &[Case], libtest: bool) -> Text {
    let mut outcomes = String::new();
    for (name, lines) in cases {
        match lines.split_first() {
            Some((first, rest)) if libtest => {
                outcomes.push_str(&format!("test {name} ... {first}\n"));
                outcomes.extend(rest.iter().map(|line| format!("{line}\n")));
                outcomes.push_str("ok\n");
            }
            _ => {
                outcomes.extend(lines.iter().map(|line| format!("{line}\n")));
                outcomes.push_str(&format!("test {name} ... ok\n"));
            }
        }
    }
    let ran = cases.len();
    Text::from(format!(
        "{header}\n\nrunning {ran} tests\n{outcomes}\ntest result: ok. {ran} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.79s\n"
    ))
}

/// The lines of `tests` among `cases`, joined in the order of `tests`, as the rules that every row
/// holds search the lines of a row's tests.
fn joined_lines(cases: &[Case], tests: &[Text]) -> Vec<Text> {
    let lines_of = |test: &Text| cases.iter().find(|(name, _)| name == test);
    let printed = tests.iter().filter_map(lines_of);
    printed.flat_map(|(_, lines)| lines.clone()).collect()
}

/// `cases` with `line` moved out of the test of `tests` that prints it into the test beside it in
/// the order of `tests`, at the place that keeps [`joined_lines`]: to the front of the next test's
/// lines where the line is its printer's last, and to the end of the lines of the test before where
/// it is its printer's first. Beside the cases stand the printer and the test that takes the line.
fn moved_beside(cases: &[Case], tests: &[Text], line: &Text) -> (Vec<Case>, String, String) {
    let lines_of = |test: &Text| {
        let found = cases.iter().find(|(name, _)| name == test);
        found.map_or(&[][..], |(_, lines)| lines.as_slice())
    };
    let from = tests
        .iter()
        .position(|test| lines_of(test).contains(line))
        .expect("a test of the row prints the line");
    let own = lines_of(&tests[from]);
    let onward = own.last() == Some(line) && from + 1 < tests.len();
    assert!(
        onward || (own.first() == Some(line) && from > 0),
        "{line} stands at an edge of the lines of {}",
        tests[from]
    );
    let to = if onward { from + 1 } else { from - 1 };
    let mut moved = cases.to_vec();
    for (name, lines) in &mut moved {
        if *name == tests[from] {
            lines.retain(|held| held != line);
        } else if *name == tests[to] && onward {
            lines.insert(0, line.clone());
        } else if *name == tests[to] {
            lines.push(line.clone());
        }
    }
    (moved, tests[from].to_string(), tests[to].to_string())
}

/// Each row of the checkout's inventory that names more than one test and that the rules of every
/// row judge alone: its lane, its id, the test that prints the last line of its sample, and the test
/// beside that one in the row's order, which takes the line in the case below. The printers are read
/// from the cases' sources: the worker's table of cases and the `println!` of each line.
const MOVED: [[&str; 4]; 7] = [
    [
        "campaigns",
        "worker-campaigns",
        "session::fresh_processes_commit_and_replay_one_session",
        "replay::fresh_processes_replay_and_reduce_a_bundle",
    ],
    [
        "campaigns",
        "fleet-replay",
        "fleet::two_fresh_processes_report_one_digest_for_every_pinned_run",
        "fleet::pinned_runs_report_their_digests",
    ],
    [
        "search-nightly",
        "serve-search-pressed",
        "net::serve_search_tests::the_pressed_search_exhausts_its_bound",
        "net::serve_search_tests::negative_control_replies_first_after_a_poll_replies_fill_starves_a_due_get",
    ],
    [
        "search-nightly",
        "fleet-scheduled-roots",
        "net::takeover_history_tests::fleet::alarm_tests::every_scenario_fires_its_expected_alarm_set_on_its_scheduled_root",
        "net::takeover_history_tests::fleet::zone_tests::a_zone_lost_after_a_pause_ends_only_the_resumed_hosts_leftover_entries",
    ],
    [
        "isa-aarch64",
        "aarch64-sha2-lone",
        "net::auth_tests::a_group_of_one_frame_runs_the_one_chain_kernel",
        "net::auth_tests::a_frame_tagged_and_authenticated_alone_runs_the_one_chain_kernel",
    ],
    [
        "isa-aarch64",
        "aarch64-polyval-crc",
        "net::data_hash_tests::the_joined_kernel_runs_and_matches_the_references",
        "net::data_hash_tests::a_changed_body_bit_changes_the_digest_and_the_checksum_of_digest_with_crc",
    ],
    [
        "isa-aarch64",
        "aarch64-sha2-tail",
        "net::tag_group_tests::header_only_groups_run_one_tail_pass_each",
        "net::sha_lanes_tests::a_tail_outside_two_to_four_equal_chains_changes_nothing",
    ],
];

/// The cases of the row `row` alone, built from the inventory and the stored sample and from no run
/// the tool writes: each test of the row in the row's order, with the lines of `lines`, the row's
/// sample, that a pattern of the test in the row's `printed` matches, in the sample's order. Each
/// line has one such test.
fn printed_cases(row: &Value, lines: &[Text]) -> Vec<Case> {
    let tests = super::text_list(super::at(row, &["tests"]));
    let Some(Value::Object(printed)) = super::at(row, &["printed"]) else {
        panic!("the row names its printers");
    };
    let mut cases: Vec<Case> = tests
        .iter()
        .map(|test| (test.clone(), Vec::new()))
        .collect();
    for line in lines {
        let shown = line.to_str().expect("a sample line of scalar values");
        let prints = |test: &Text| {
            let Some(Value::Array(patterns)) = printed.get_text(test) else {
                return false;
            };
            patterns.iter().any(|pattern| {
                let Value::String(pattern) = pattern else {
                    panic!("a pattern is a string");
                };
                let pattern = pattern.to_str().expect("a pattern of scalar values");
                let compiled = crate::selector::Pattern::compile(pattern).expect("it compiles");
                matches!(compiled.search(shown), Ok(Some(_)))
            })
        };
        let owners: Vec<usize> = (0..tests.len()).filter(|at| prints(&tests[*at])).collect();
        assert_eq!(owners.len(), 1, "one test of the row prints {line}");
        cases[owners[0]].1.push(line.clone());
    }
    cases
}

/// A line counts from the test of its row that prints it. The input of each row of [`MOVED`] is built
/// here from the inventory and the stored sample, apart from the tool's own sample run: the row's
/// tests alone, each with the sample lines its patterns in `printed` match. That run is credited. The
/// run that differs from it by the row's last sample line, moved into the test beside its printer, is
/// refused for that line. Ahead of each judgment the case holds the move to the two tests that
/// [`MOVED`] names and the row's joined lines to what they were: both tests still pass, and the bound,
/// each witness and the member expression search the same lines. The lane's sample run holds each
/// row's tests with the same lines as the input built here.
#[test]
fn a_line_moved_to_the_test_beside_its_printer_is_refused_though_the_joined_lines_stand() {
    const WORKER: &str = "     Running src/worker.rs (target/debug/deps/sim_worker-0123abcd)";
    const LIBRARY: &str = "     Running unittests src/lib.rs (target/debug/deps/kestrike-0123abcd)";
    let inventory = declared();
    let all = samples(&inventory).expect("every row has sample lines");
    let (mut found, mut refused, mut built) = (Vec::new(), Vec::new(), Vec::new());
    for [lane_name, id, printer, taker] in MOVED {
        let lanes = test_lanes(&inventory).into_iter();
        let (_, lane) = lanes
            .into_iter()
            .find(|(name, _)| **name == lane_name)
            .expect("the lane");
        let libtest = crate::selector::libtest_lane(&top(), lane).expect("the lane's harness");
        let header = if libtest { LIBRARY } else { WORKER };
        let row = super::lane_rows(lane)
            .iter()
            .find(|row| super::row_id(row) == id)
            .expect("the row");
        let tests = super::text_list(super::at(row, &["tests"]));
        let (_, lines) = all
            .iter()
            .find(|(held, _)| *held == id)
            .expect("its sample");
        let cases = printed_cases(row, lines);
        let placed = lane_text(header, &cases, libtest);
        assert_eq!(row_verdict(lane, id, &placed), (true, Vec::new()), "{id}");
        let line = lines.last().expect("a sample line");
        let (moved, from, to) = moved_beside(&cases, &tests, line);
        assert_eq!([from.as_str(), to.as_str()], [printer, taker], "{id}");
        assert_eq!(joined_lines(&moved, &tests), joined_lines(&cases, &tests));
        found.push(row_verdict(lane, id, &lane_text(header, &moved, libtest)));
        refused.push((
            false,
            vec![format!("{taker} prints 1 lines that {printer} prints")],
        ));
        built.push((lane, id, libtest, cases));
    }
    assert_eq!(found, refused);
    for (lane, id, libtest, cases) in built {
        let sample = super::lane_run(&top(), &inventory, lane, &all, None).expect("the sample");
        let run = Text::from(format!("{}\n{}", sample.header, sample.outcomes));
        let ran = crate::selector::test_outputs(&run, !libtest);
        let ran = ran.expect("the sample's outputs read");
        let placed = lane_text(&sample.header, &ran, libtest);
        assert_eq!(row_verdict(lane, id, &placed), (true, Vec::new()), "{id}");
        for case in &cases {
            assert!(ran.contains(case), "the sample run holds {} so", case.0);
        }
    }
}

/// The long-run lane of the checkout's inventory with the `fleet-scenarios` row alone, the lines of
/// the row's sample run that the sweep prints, and those that the digest case prints.
fn scenarios_lane() -> (Value, Vec<Text>, Vec<Text>) {
    let inventory = declared();
    let (row, lines) = fleet_sample();
    let Value::Object(lane) = long_run_lane(&inventory) else {
        panic!("the lane is an object");
    };
    let mut lane = lane.clone();
    lane.insert("rows", Value::Array(vec![row]));
    let unlabelled = Text::from(UNLABELLED);
    let (own, swept) = lines
        .into_iter()
        .partition(|line| line.starts_with(&unlabelled));
    (Value::Object(lane), swept, own)
}

/// A digest row counts in the form the worker writes it in: from its first code point to its last
/// in the text the judge is given, with its process label and its root as the worker prints a number, in decimal
/// digits with no leading zero, and with each process's rows in the order of the row's members, the
/// drawn cycles last. Each run below differs from the row's sample run by one fault in the rows of
/// one fresh process, and the judge refuses it: a blank behind a row, a blank ahead of one, the root
/// `01`, the label `02`, and two rows of one process in each other's places.
#[test]
fn a_digest_row_outside_the_worker_s_form_or_its_order_is_refused_in_the_lane_s_text() {
    let (lane, swept, own) = scenarios_lane();
    let sample = two_tests(&swept, &own);
    assert_eq!(fleet_verdict(&lane, &sample), (true, Vec::new()));
    let row_of = |process: u32| {
        let start = Text::from(format!("fleet: process {process} scenario-digest "));
        let found = swept.iter().position(|line| line.starts_with(&start));
        found.expect("the process's first digest row")
    };
    let (first, second) = (row_of(1), row_of(2));
    let name = digest_scenario(&swept[first]);
    assert_eq!(digest_scenario(&swept[second]), name);
    let changed = |at: usize, change: &dyn Fn(String) -> String| {
        let mut lines = swept.clone();
        lines[at] = Text::from(change(swept[at].to_string()));
        assert_ne!(lines[at], swept[at]);
        fleet_verdict(&lane, &two_tests(&lines, &own))
    };
    let mut exchanged = swept.clone();
    exchanged.swap(first, first + 1);
    assert_ne!(digest_scenario(&swept[first + 1]), name);
    let found = [
        changed(first, &|row| format!("{row} ")),
        changed(first, &|row| format!(" {row}")),
        changed(first, &|row| row.replacen(" root 1: ", " root 01: ", 1)),
        changed(second, &|row| row.replacen("process 2 ", "process 02 ", 1)),
        fleet_verdict(&lane, &two_tests(&exchanged, &own)),
    ];
    let outside = |process: u32| {
        let reasons = vec![
            "1 digest rows are outside the row's form".to_owned(),
            format!("process {process} reports no digest row of {name} root 1"),
        ];
        (false, reasons)
    };
    let order = "process 1 reports its digest rows out of the order of the row's members";
    let refused = [
        outside(1),
        outside(1),
        outside(1),
        outside(2),
        (false, vec![order.to_owned()]),
    ];
    assert_eq!(found, refused);
}

/// A run of the row's two tests in which the digest case prints its first digest row on its start
/// line, with `ahead` between `... ` and the row and `behind` behind the row, its other rows on lines
/// of their own and a lone `ok` behind the last; the sweep's lines stand ahead of its outcome.
fn first_row_on_the_start_line(swept: &[Text], own: &[Text], ahead: &str, behind: &str) -> Text {
    let mut outcomes: String = swept.iter().map(|line| format!("{line}\n")).collect();
    outcomes.push_str(&format!("test {SWEEP_TEST} ... ok\n"));
    let (first, rest) = own.split_first().expect("the digest case's first row");
    outcomes.push_str(&format!("test {DIGEST_TEST} ... {ahead}{first}{behind}\n"));
    outcomes.extend(rest.iter().map(|line| format!("{line}\n")));
    outcomes.push_str("ok\n");
    Text::from(format!(
        "     Running src/worker.rs (target/debug/deps/sim_worker-0123abcd)\n\nrunning 2 tests\n{outcomes}\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.79s\n"
    ))
}

/// A digest row that a case prints on its start line, behind `... `, holds the row's form from
/// the row's own first code point in the text of the run to the line's end. The run whose digest case prints its
/// first row there and the others on lines of their own is credited; the same run with one blank
/// behind that first row, and the one with one blank ahead of it, is refused as a run with such a
/// blank on a row's own line is: the row stands outside the form and the lane's process holds no row
/// of its scenario.
#[test]
fn a_digest_row_on_a_start_line_holds_the_form_from_its_own_first_code_point_to_the_line_s_end() {
    let (lane, swept, own) = scenarios_lane();
    let name = digest_scenario(&own[0]);
    let judged = |ahead: &str, behind: &str| {
        fleet_verdict(
            &lane,
            &first_row_on_the_start_line(&swept, &own, ahead, behind),
        )
    };
    assert_eq!(judged("", ""), (true, Vec::new()));
    let outside = (
        false,
        vec![
            "1 digest rows are outside the row's form".to_owned(),
            format!("the lane's process reports no digest row of {name} root 1"),
        ],
    );
    assert_eq!(judged("", " "), outside);
    assert_eq!(judged(" ", ""), outside);
}

/// The run in which the test `on` of the fleet's two prints `extra` on its start line, behind
/// `... ` and `ahead`, then its lines on lines of their own and a lone `ok` behind the last; the
/// other test runs first, and its lines stand ahead of its outcome line.
fn extra_row_on_the_start_line(
    swept: &[Text],
    own: &[Text],
    on: &str,
    ahead: &str,
    extra: &Text,
) -> Text {
    let body =
        |lines: &[Text]| -> String { lines.iter().map(|line| format!("{line}\n")).collect() };
    let (first, started) = if on == SWEEP_TEST {
        ((DIGEST_TEST, own), swept)
    } else {
        ((SWEEP_TEST, swept), own)
    };
    let outcomes = format!(
        "{}test {} ... ok\ntest {on} ... {ahead}{extra}\n{}ok\n",
        body(first.1),
        first.0,
        body(started)
    );
    Text::from(format!(
        "     Running src/worker.rs (target/debug/deps/sim_worker-0123abcd)\n\nrunning 2 tests\n{outcomes}\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.79s\n"
    ))
}

/// Which test should have printed a digest row, and whether the row holds its form, are decided on
/// the same text: the row as the reader gives it, once it is stripped. A run that holds every row the
/// judge asks and, in the digest case's output, one row more under a process's label is refused as a
/// run in which the digest case prints a line of the sweep's, and so is the run that holds one row
/// more with no label in the sweep's output. The extra row stands on the start line of its case, and
/// the run is refused alike where one blank more stands between the `... ` and the row, which the
/// rule on a row's form strips before it tells whose row the line is, and where the row stands on a
/// line of its own behind a blank.
#[test]
fn an_extra_digest_row_of_the_other_test_on_a_start_line_is_refused_as_another_test_s_line() {
    let (lane, swept, own) = scenarios_lane();
    let labelled = Text::from("fleet: process 1 scenario-digest ");
    let labelled = swept.iter().find(|line| line.starts_with(&labelled));
    let labelled = labelled.expect("the first process's first digest row");
    let refused = |printer: &str, owner: &str| {
        (
            false,
            vec![format!("{printer} prints 1 lines that {owner} prints")],
        )
    };
    for ahead in ["", " "] {
        let in_digests = extra_row_on_the_start_line(&swept, &own, DIGEST_TEST, ahead, labelled);
        assert_eq!(
            fleet_verdict(&lane, &in_digests),
            refused(DIGEST_TEST, SWEEP_TEST),
            "{ahead:?}"
        );
        let in_sweep = extra_row_on_the_start_line(&swept, &own, SWEEP_TEST, ahead, &own[0]);
        assert_eq!(
            fleet_verdict(&lane, &in_sweep),
            refused(SWEEP_TEST, DIGEST_TEST),
            "{ahead:?}"
        );
    }
    // The same row on a line of its own behind a blank, which the reader strips, is refused alike.
    let mut longer = own.clone();
    longer.insert(0, Text::from(format!(" {labelled}")));
    assert_eq!(
        fleet_verdict(&lane, &two_tests(&swept, &longer)),
        refused(DIGEST_TEST, SWEEP_TEST)
    );
    let mut longer = swept.clone();
    longer.insert(0, Text::from(format!(" {}", own[0])));
    assert_eq!(
        fleet_verdict(&lane, &two_tests(&longer, &own)),
        refused(SWEEP_TEST, DIGEST_TEST)
    );
}

/// The judge decides a line it is handed by the line as it stands, with no blank taken from either
/// end. The process prefix alone, which ends at its blank, starts as a digest row and holds no row's
/// form, so it counts as a row outside the form. A count line with blanks ahead of it, among the
/// digest case's lines, starts as no line the judge reads and gives no reason. A digest row with a
/// blank ahead of it starts as no digest row, so its process holds no row of its scenario.
#[test]
fn a_line_handed_to_the_judge_counts_by_its_own_first_code_points() {
    use crate::selector::judge_fleet_scenarios;
    let (row, lines) = fleet_sample();
    let unlabelled = Text::from(UNLABELLED);
    let (own, swept): (Vec<Text>, Vec<Text>) = lines
        .into_iter()
        .partition(|line| line.starts_with(&unlabelled));
    let judged = |swept: &[Text], own: &[Text]| -> Vec<String> {
        let (sweep, digests) = (Text::from(SWEEP_TEST), Text::from(DIGEST_TEST));
        let reasons = judge_fleet_scenarios(&row, &[(&sweep, swept), (&digests, own)]);
        let reasons = reasons.expect("the judge reads the row");
        reasons.iter().map(ToString::to_string).collect()
    };
    assert_eq!(judged(&swept, &own), Vec::<String>::new());
    let mut prefixed = swept.clone();
    prefixed.push(Text::from("fleet: process "));
    assert_eq!(
        judged(&prefixed, &own),
        ["1 digest rows are outside the row's form"]
    );
    let count = Text::from("fleet: scenarios: ");
    let count = swept.iter().find(|line| line.starts_with(&count));
    let mut indented = own.clone();
    indented.push(Text::from(format!("  {}", count.expect("the count line"))));
    assert_eq!(judged(&swept, &indented), Vec::<String>::new());
    let labelled = Text::from("fleet: process 1 scenario-digest ");
    let first = swept.iter().position(|line| line.starts_with(&labelled));
    let first = first.expect("the first process's first digest row");
    let name = digest_scenario(&swept[first]);
    let mut led = swept.clone();
    led[first] = Text::from(format!(" {}", swept[first]));
    assert_eq!(
        judged(&led, &own),
        [format!("process 1 reports no digest row of {name} root 1")]
    );
}

/// A carriage return ends a line for every rule of the judge, as a line feed does, and a carriage
/// return with a line feed behind it ends one line: no line the judge reads holds either. The row's
/// sample run with a carriage return ahead of each line feed is read as the sample run, each digest
/// row in the worker's form among its lines, and is credited.
#[test]
fn a_carriage_return_ahead_of_the_line_feed_ends_a_digest_row_and_stands_in_no_line() {
    let (lane, swept, own) = scenarios_lane();
    let returned = two_tests(&swept, &own).to_string().replace('\n', "\r\n");
    assert_eq!(
        fleet_verdict(&lane, &Text::from(returned)),
        (true, Vec::new())
    );
}

/// What [`printer_problems`](super::printer_problems) reports of the row `fleet-replay` of the
/// checkout's inventory once `change` has edited the row's members.
fn replay_problems(change: impl FnOnce(&mut crate::json::Object)) -> Vec<String> {
    let inventory = declared();
    let lanes = test_lanes(&inventory).into_iter();
    let mut rows = lanes.flat_map(|(_, lane)| super::lane_rows(lane).iter());
    let mut row = rows
        .find(|row| super::row_id(row) == "fleet-replay")
        .expect("the row")
        .clone();
    let Value::Object(members) = &mut row else {
        panic!("the row is an object");
    };
    change(members);
    let problems = super::printer_problems(&row).expect("the row's `printed` reads");
    problems.iter().map(ToString::to_string).collect()
}

/// [`printer_problems`](super::printer_problems), the rule by which `check` holds a row of more than
/// one test to its `printed` member, reports nothing of the row `fleet-replay` as the checkout
/// declares it. Without the member it reports the row, since a line of either test would
/// count from the other; so it does a test in the member that is none of the row's, a sample line
/// that the patterns of both tests match, or of neither, and a sample line whose search under a
/// pattern of the member passes the matcher's bound of steps. The case of `check` itself holds the rule
/// in `check`'s list, by its exit status and its words.
#[test]
fn the_rule_of_a_row_s_printers_reports_each_line_that_lacks_its_one_printer() {
    const REPORT: &str = "fleet::pinned_runs_report_their_digests";
    const ACROSS: &str = "fleet::two_fresh_processes_report_one_digest_for_every_pinned_run";
    const SENTENCE: &str = "fleet: 11 pinned digests reported alike by two fresh processes";
    let patterns = |texts: &[&str]| {
        Value::Array(
            texts
                .iter()
                .map(|text| Value::String(Text::from(*text)))
                .collect(),
        )
    };
    let printed = |members: &mut crate::json::Object| -> crate::json::Object {
        match members.remove("printed") {
            Some(Value::Object(printed)) => printed,
            other => panic!("the row's `printed`, not {other:?}"),
        }
    };
    assert_eq!(replay_problems(|_| {}), Vec::<String>::new());
    assert_eq!(
        replay_problems(|members| drop(printed(members))),
        [
            "the qualified row fleet-replay names 2 tests and no `printed`: each line it judges needs the one test that prints it"
        ]
    );
    let outside = replay_problems(|members| {
        let mut named = printed(members);
        named.insert("fleet::another", patterns(&["^none$"]));
        members.insert("printed", Value::Object(named));
    });
    assert_eq!(
        outside,
        [
            "`printed` of the qualified row fleet-replay names fleet::another, which is no test of the row"
        ]
    );
    let of_both = replay_problems(|members| {
        let mut named = printed(members);
        named.insert(REPORT, patterns(&["^fleet: "]));
        members.insert("printed", Value::Object(named));
    });
    let printed_by = |count: usize| {
        format!(
            "the sample line '{SENTENCE}' of the qualified row fleet-replay is printed by {count} of the tests in its `printed`, and one test prints a line"
        )
    };
    assert_eq!(of_both, [printed_by(2)]);
    let of_neither = replay_problems(|members| {
        let mut named = printed(members);
        named.insert(ACROSS, patterns(&[]));
        members.insert("printed", Value::Object(named));
    });
    assert_eq!(of_neither, [printed_by(0)]);
    // A search past the matcher's bound of steps gives no answer on whether the pattern matches: the
    // line is reported, and is not taken for a line that the report case does not print.
    let unsearched = replay_problems(|members| {
        let mut named = printed(members);
        let Some(Value::Array(own)) = named.get_mut(REPORT) else {
            panic!("the report case's patterns");
        };
        own.push(Value::String(Text::from(
            "^fleet: (?:[a-z0-9 ]|[a-z0-9 ])*!",
        )));
        members.insert("printed", Value::Object(named));
    });
    assert_eq!(
        unsearched,
        [format!(
            "the sample line '{SENTENCE}' of the qualified row fleet-replay passes the matcher's bound of steps under a pattern of {REPORT} in its `printed`"
        )]
    );
    let unread = crate::json::parse(r#"{"id": "row", "printed": {"one": ["("]}}"#);
    let refused = super::printers(&unread.expect("the row is JSON")).err();
    assert_eq!(
        refused.expect("no regular expression").to_string(),
        "the qualified row row needs a `printed` that gives each test a list of regular expressions"
    );
}
