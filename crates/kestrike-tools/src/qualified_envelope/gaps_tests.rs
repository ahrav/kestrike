//! Each recorded row holds a gap rule's inputs and the list the rule returned or the exception it raised
//! under Python; the cases run the Rust rules on the same JSON values and compare.

use std::cell::Cell;
use std::sync::LazyLock;

use super::{
    Basis, Domain, Fault, deadline_gaps, guest_resource_gaps, host_gaps, measurement_gaps,
};
use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("gaps_recorded.json")).expect("the recorded document is JSON")
});

fn document() -> &'static Object {
    match &*RECORDED {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
}

fn object<'a>(value: &'a Value, what: &str) -> &'a Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{what} is an object, not {other:?}"),
    }
}

fn text<'a>(value: &'a Value, what: &str) -> &'a Text {
    match value {
        Value::String(text) => text,
        other => panic!("{what} is a string, not {other:?}"),
    }
}

fn texts(value: &Value, what: &str) -> Vec<Text> {
    match value {
        Value::Array(items) => items.iter().map(|item| text(item, what).clone()).collect(),
        other => panic!("{what} is a list, not {other:?}"),
    }
}

struct Row {
    group: Text,
    name: Text,
    function: Text,
    args: &'static Object,
    returned: Option<Vec<Text>>,
    raised: Option<Text>,
    difference: Option<Text>,
}

impl Row {
    fn arg(&self, key: &str) -> &'static Value {
        self.args
            .get(key)
            .unwrap_or_else(|| panic!("the row {} holds the argument {key}", self.name))
    }

    fn domain(&self) -> Domain {
        let name = text(self.arg("domain"), "a row's domain");
        name.to_str()
            .and_then(Domain::from_name)
            .expect("a recorded domain is asan or qemu")
    }
}

fn rows() -> Vec<Row> {
    let Some(Value::Array(rows)) = document().get("rows") else {
        panic!("the recorded document holds a list of rows");
    };
    rows.iter()
        .map(|row| {
            let row = object(row, "a row");
            let field = |key: &str| row.get(key).map(|value| text(value, key).clone());
            Row {
                group: field("group").expect("a row names its group"),
                name: field("row").expect("a row names itself"),
                function: field("function").expect("a row names its rule"),
                args: object(row.get("args").expect("a row holds its arguments"), "args"),
                returned: row
                    .get("returns")
                    .map(|value| texts(value, "a returned list")),
                raised: field("raises"),
                difference: field("difference"),
            }
        })
        .collect()
}

/// The reader passed to `deadline_gaps` parses the row's recorded inventory as JSON and returns its
/// `qemu` entry. A `null` inventory yields `Fault::Inventory("no such file")`. Each call adds one to
/// `calls`.
fn reader<'a>(row: &Row, calls: &'a Cell<usize>) -> impl FnMut() -> Result<Value, Fault> + 'a {
    let name = text(row.arg("inventory"), "an inventory's name");
    let inventories = object(
        document()
            .get("inventories")
            .expect("the document holds the inventories"),
        "the inventories",
    );
    let file = inventories
        .get_text(name)
        .unwrap_or_else(|| panic!("the row {} names a recorded inventory", row.name));
    move || {
        calls.set(calls.get() + 1);
        let Value::String(file) = file else {
            return Err(Fault::Inventory(Text::from("no such file")));
        };
        let parsed = json::parse(file.to_str().expect("a recorded inventory is UTF-8"))
            .map_err(|error| Fault::Inventory(Text::from(error.to_string())))?;
        match parsed {
            Value::Object(document) => document
                .get("qemu")
                .cloned()
                .ok_or_else(|| Fault::Inventory(Text::from("the inventory holds no qemu entry"))),
            _ => Err(Fault::Inventory(Text::from("the inventory is no record"))),
        }
    }
}

fn basis(row: &Row) -> Basis<'static> {
    Basis::new(row.arg("measured"), row.domain())
        .unwrap_or_else(|gaps| panic!("the row {} holds a basis, not {gaps:?}", row.name))
}

/// The Rust rule's outcome on the row's arguments, with the count of the inventory's reads.
fn outcome(row: &Row) -> (Result<Vec<Text>, Fault>, usize) {
    let calls = Cell::new(0);
    let found = match row.function.to_str() {
        Some("measurement_gaps") => Ok(measurement_gaps(row.arg("measured"), row.domain())),
        Some("guest_resource_gaps") => Ok(guest_resource_gaps(
            row.arg("measured"),
            row.arg("resources"),
        )),
        Some("deadline_gaps") => {
            deadline_gaps(&basis(row), row.arg("deadlines"), reader(row, &calls))
        }
        Some("host_gaps") => host_gaps(&basis(row), object(row.arg("host"), "a row's host")),
        _ => panic!(
            "the row {} names a gap rule, not {}",
            row.name, row.function
        ),
    };
    (found, calls.get())
}

/// Python 3.9 writes a code point that Unicode 13.0 leaves unassigned by its escape, and
/// `Text::repr` writes the code point itself; these are the recorded code points of that kind.
const UNASSIGNED: [(&str, &str); 2] = [("\\u0378", "\u{378}"), ("\\U0001fae0", "\u{1fae0}")];

/// The rows whose Rust outcome differs from the recorded one by a stated difference.
const DIFFERENCES: [&str; 10] = [
    "an asan basis whose runners are a text",
    "an asan basis whose runners are a record",
    "no namespace case and no drain",
    "cases an empty record",
    "cases an empty text",
    "a float deadline",
    "a boolean deadline",
    "a float drain",
    "a code point unassigned in Unicode 13.0",
    "a code point assigned after Unicode 13.0",
];

/// Rust reports `Fault::Unbounded` exactly when the recorded Python exception starts with
/// `OverflowError`. Rust returns `Fault::Shape` for every recorded difference except those starting
/// with `Text::repr`, where it gives Python's list with the code point written as itself.
#[test]
fn every_recorded_row_gives_the_recorded_list_or_a_fault_where_python_raised() {
    let rows = rows();
    assert!(rows.len() > 300, "{} recorded rows", rows.len());
    for row in &rows {
        let (found, _) = outcome(row);
        let at = format!("{} / {} / {}", row.group, row.name, row.function);
        match (&row.returned, &row.raised, &row.difference) {
            (Some(list), None, None) => assert_eq!(found.as_ref(), Ok(list), "{at}"),
            (None, Some(raised), None) => {
                let unbounded = matches!(found, Err(Fault::Unbounded { .. }));
                assert!(found.is_err(), "{at}: {found:?}");
                assert_eq!(
                    unbounded,
                    raised.to_string().starts_with("OverflowError"),
                    "{at}: {found:?}"
                );
            }
            (Some(list), None, Some(difference))
                if difference.to_string().starts_with("Text::repr") =>
            {
                let written: Vec<Text> = list
                    .iter()
                    .map(|sentence| {
                        UNASSIGNED
                            .iter()
                            .fold(sentence.clone(), |sentence, (escape, point)| {
                                sentence.replace(&Text::from(*escape), &Text::from(*point))
                            })
                    })
                    .collect();
                assert_ne!(&written, list, "{at}");
                assert_eq!(found, Ok(written), "{at}");
            }
            (Some(_), None, Some(_)) => {
                assert!(matches!(found, Err(Fault::Shape { .. })), "{at}: {found:?}");
            }
            _ => panic!("{at} holds a list or an exception"),
        }
    }
    let differing: Vec<String> = rows
        .iter()
        .filter(|row| row.difference.is_some())
        .map(|row| row.name.to_string())
        .collect();
    assert_eq!(differing, DIFFERENCES);
}

/// What a row of the self-test asserts of the writer's first refusal.
enum First {
    Is(&'static str),
    /// The first sentence holds each piece, in order.
    Holds(&'static [&'static str]),
    /// Every rule the writer reaches returns an empty list.
    Passes,
}

fn holds_in_order(sentence: &Text, pieces: &[&str]) -> bool {
    let mut rest = sentence.to_string();
    pieces.iter().all(|piece| match rest.find(piece) {
        Some(at) => {
            rest = rest.split_off(at + piece.len());
            true
        }
        None => false,
    })
}

/// For each expected name in `group`, the helper checks each row's recorded result and verifies that
/// `measurement_gaps` comes first. A nonempty `measurement_gaps` result ends the chain; an empty one
/// requires `deadline_gaps`, followed in `Domain::Qemu` by `host_gaps` and `guest_resource_gaps`. The
/// helper checks the first sentence across all results against `First` and requires the runs of row
/// names to match `expected` in order.
fn check_writer_rows(group: &str, expected: &[(&str, First)]) {
    let rows: Vec<Row> = rows()
        .into_iter()
        .filter(|row| row.group == group)
        .collect();
    let mut names: Vec<String> = rows.iter().map(|row| row.name.to_string()).collect();
    names.dedup();
    let wanted: Vec<&str> = expected.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, wanted, "the rows of {group}");
    for (name, first) in expected {
        let chain: Vec<&Row> = rows.iter().filter(|row| row.name == *name).collect();
        let lists: Vec<Vec<Text>> = chain
            .iter()
            .map(|row| {
                let found = outcome(row)
                    .0
                    .unwrap_or_else(|fault| panic!("{name}: {fault}"));
                assert_eq!(
                    Some(&found),
                    row.returned.as_ref(),
                    "{name} / {}",
                    row.function
                );
                found
            })
            .collect();
        let rules: Vec<String> = chain.iter().map(|row| row.function.to_string()).collect();
        let reached: &[&str] = match (lists[0].is_empty(), chain[0].domain()) {
            (false, _) => &["measurement_gaps"],
            (true, Domain::Asan) => &["measurement_gaps", "deadline_gaps"],
            (true, Domain::Qemu) => &[
                "measurement_gaps",
                "deadline_gaps",
                "host_gaps",
                "guest_resource_gaps",
            ],
        };
        assert_eq!(rules, reached, "{name}");
        let sentence = lists.iter().flatten().next();
        match first {
            First::Is(text) => assert_eq!(sentence, Some(&Text::from(*text)), "{name}"),
            First::Holds(pieces) => assert!(
                sentence.is_some_and(|sentence| holds_in_order(sentence, pieces)),
                "{name}: {sentence:?}"
            ),
            First::Passes => assert_eq!(sentence, None, "{name}"),
        }
    }
}

#[test]
fn guest_resources_must_match_a_complete_measured_configuration() {
    const GUEST: First = First::Holds(&["positive integer guest"]);
    check_writer_rows(
        "guest_resources_must_match_a_complete_measured_configuration",
        &[
            (
                "resource cpus",
                First::Holds(&["guest cpus", "differs from measured"]),
            ),
            (
                "resource memory_mib",
                First::Holds(&["guest memory_mib", "differs from measured"]),
            ),
            (
                "resource backing_mib",
                First::Holds(&["guest backing_mib", "differs from measured"]),
            ),
            ("measured guest null", GUEST),
            ("measured guest empty", GUEST),
            ("measured guest boolean cpus", GUEST),
            ("measured guest zero memory", GUEST),
            ("measured guest float backing", GUEST),
        ],
    );
}

#[test]
fn a_deadline_below_its_measured_basis_times_its_factor_is_refused() {
    check_writer_rows(
        "a_deadline_below_its_measured_basis_times_its_factor_is_refused",
        &[
            (
                "build",
                First::Is("the build deadline 11m is below 4 times the measured 175 s (12m)"),
            ),
            (
                "run",
                First::Is("the run deadline 10m is below 10 times the measured 61 s (11m)"),
            ),
            ("least build", First::Passes),
            ("least run", First::Passes),
            (
                "handshake",
                First::Is("the handshake deadline 2m is below 4 times the measured 40 s (3m)"),
            ),
            (
                "zero run",
                First::Is("the run deadline 0m is no positive bound"),
            ),
        ],
    );
}

#[test]
fn either_peak_over_the_measured_memory_is_refused() {
    const OVER: First = First::Holds(&["20000 MiB exceeds the measured memory 12288 MiB"]);
    check_writer_rows(
        "either_peak_over_the_measured_memory_is_refused",
        &[("build_peak_rss_mib", OVER), ("peak_rss_mib", OVER)],
    );
}

/// `committed_members` returns the committed inventory's `namespace_cases` deadlines in seconds,
/// followed by `member_drain_seconds`.
fn committed_members() -> (Vec<u64>, u64) {
    let Some(Value::String(file)) = object(
        document()
            .get("inventories")
            .expect("the document holds the inventories"),
        "the inventories",
    )
    .get("committed") else {
        panic!("the document records the committed inventory");
    };
    let parsed = json::parse(file.to_str().expect("a recorded inventory is UTF-8"))
        .expect("the committed inventory is JSON");
    let qemu = object(
        object(&parsed, "the inventory")
            .get("qemu")
            .expect("a qemu entry"),
        "qemu",
    );
    let whole = |value: &Value| match value {
        Value::Integer(integer) => integer.to_string().parse::<u64>().expect("a small integer"),
        other => panic!("the committed inventory holds integers, not {other:?}"),
    };
    let Some(Value::Array(cases)) = qemu.get("namespace_cases") else {
        panic!("the committed entry lists its namespace cases");
    };
    let deadlines = cases
        .iter()
        .map(|case| {
            whole(
                object(case, "a case")
                    .get("deadline_seconds")
                    .expect("a deadline"),
            )
        })
        .collect();
    (
        deadlines,
        whole(qemu.get("member_drain_seconds").expect("a drain")),
    )
}

/// The run deadline's least bound is the measured binder run times 10 plus each member's deadline
/// and drain, and the drains move it a whole minute past the bound of the deadlines alone, so the rows
/// at the bound and one minute below distinguish the two formulas.
#[test]
fn the_run_deadline_covers_the_namespace_members_after_the_measured_binder_checks() {
    let (deadlines, drain) = committed_members();
    let members: u64 = deadlines.iter().map(|seconds| seconds + drain).sum();
    let least = (30 * 10 + members).div_ceil(60);
    let without_drains = (30 * 10 + deadlines.iter().sum::<u64>()).div_ceil(60);
    assert!(least > without_drains, "the members' drains move the bound");
    assert_eq!(least, 15);
    check_writer_rows(
        "the_run_deadline_covers_the_namespace_members_after_the_measured_binder_checks",
        &[
            ("the least run deadline", First::Passes),
            (
                "one minute below",
                First::Is(
                    "the run deadline 14m is below 10 times the measured 30 s plus the namespace members' 600 s (15m)",
                ),
            ),
        ],
    );
}

/// The deadline rule calls the caller's function once for a `qemu` basis whose `run_minutes` is a
/// positive integer, where the run's added seconds are read, and never for another row; the rows of
/// both arms differ in the domain or in `run_minutes` alone among the inputs the rule reads there.
#[test]
fn the_inventory_is_read_once_behind_a_positive_run_deadline_of_the_guest_lane_and_never_else() {
    let (mut read, mut unread) = (0, 0);
    for row in rows().iter().filter(|row| row.function == "deadline_gaps") {
        let positive_run = match row.arg("deadlines") {
            Value::Object(deadlines) => deadlines
                .get("run_minutes")
                .is_some_and(|minutes| super::positive(minutes, super::Kinds::Integers)),
            _ => false,
        };
        let expected = usize::from(row.domain() == Domain::Qemu && positive_run);
        let (_, calls) = outcome(row);
        assert_eq!(calls, expected, "{} / {}", row.group, row.name);
        if expected == 1 {
            read += 1
        } else {
            unread += 1
        }
    }
    assert!(
        read > 10 && unread > 10,
        "{read} rows read the inventory and {unread} rows do not"
    );
}

/// [`Basis::new`] gives the rule's gaps as its refusal, and a basis of its domain where the list is
/// empty.
#[test]
fn a_basis_stands_exactly_where_the_measurement_has_no_gap() {
    let (mut bases, mut refused) = (0, 0);
    for row in rows()
        .iter()
        .filter(|row| row.function == "measurement_gaps")
    {
        let gaps = measurement_gaps(row.arg("measured"), row.domain());
        match Basis::new(row.arg("measured"), row.domain()) {
            Ok(basis) => {
                assert!(gaps.is_empty(), "{}: {gaps:?}", row.name);
                assert_eq!(basis.domain(), row.domain());
                bases += 1;
            }
            Err(found) => {
                assert_eq!(found, gaps, "{}", row.name);
                assert!(!found.is_empty(), "{}", row.name);
                refused += 1;
            }
        }
    }
    assert!(
        bases > 10 && refused > 10,
        "{bases} bases and {refused} refusals"
    );
}

fn fault_of(group: &str, name: &str) -> String {
    let row = rows()
        .into_iter()
        .find(|row| row.group == group && row.name == name)
        .unwrap_or_else(|| panic!("the row {name} is recorded"));
    match outcome(&row).0 {
        Err(fault) => fault.to_string(),
        Ok(list) => panic!("{name} gives a fault, not {list:?}"),
    }
}

#[test]
fn a_fault_names_the_member_and_what_it_holds() {
    for (group, name, sentence) in [
        (
            "host_gaps",
            "an asan basis with a text host",
            "the measurement's host holds 'stub', where a record is required",
        ),
        (
            "host_gaps",
            "an asan basis whose runners are a text",
            "the measurement's host.runners holds 'kestrike-heavy-1', where a list is required",
        ),
        (
            "host_gaps",
            "an asan basis whose runners are a record",
            "the measurement's host.runners holds dict, where a list is required",
        ),
        (
            "host_gaps",
            "an asan basis with a host with no accelerator",
            "the measurement's host.accel is absent, where a value is required",
        ),
        (
            "inventory states",
            "absent",
            "the inventory's qemu entry is unread: no such file",
        ),
        (
            "inventory states",
            "qemu not a record",
            "the inventory's qemu entry holds list, where a record is required",
        ),
        (
            "inventory states",
            "a case with no deadline",
            "the inventory's qemu entry.namespace_cases[0].deadline_seconds is absent, where an integer is required",
        ),
        (
            "inventory states",
            "a float drain",
            "the inventory's qemu entry.member_drain_seconds holds 10.0, where an integer is required",
        ),
        (
            "inventory states",
            "no namespace case and no drain",
            "the inventory's qemu entry.member_drain_seconds is absent, where an integer is required",
        ),
        (
            "inventory states",
            "a deadline of 400 digits",
            "the least bound of the run deadline lies past the largest double",
        ),
        (
            "inventory states",
            "a handshake gap ahead of an unreadable inventory",
            "the inventory's qemu entry is unread: no such file",
        ),
    ] {
        assert_eq!(fault_of(group, name), sentence, "{name}");
    }
}
