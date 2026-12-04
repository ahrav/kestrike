//! Each recorded row holds a gap rule's inputs and the list the rule returned or the exception it raised
//! under Python; the cases run the Rust rules on the same JSON values and compare.

use std::cell::Cell;
use std::sync::LazyLock;

use super::{
    Basis, Domain, Fault, deadline_gaps, guest_resource_gaps, host_gaps, measurement_gaps,
};
use crate::json::{self, Integer, Object, Value};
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
/// `qemu` entry. A `null` inventory yields the reason `no such file`. Each call adds one to `calls`.
fn reader<'a>(row: &Row, calls: &'a Cell<usize>) -> impl FnMut() -> Result<Value, Text> + 'a {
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
            return Err(Text::from("no such file"));
        };
        let parsed = json::parse(file.to_str().expect("a recorded inventory is UTF-8"))
            .map_err(|error| Text::from(error.to_string()))?;
        match parsed {
            Value::Object(document) => document
                .get("qemu")
                .cloned()
                .ok_or_else(|| Text::from("the inventory holds no qemu entry")),
            _ => Err(Text::from("the inventory is no record")),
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

const HOST: &str = "the measurement's host";
const ENTRY: &str = "the inventory's qemu entry";
const UNREAD: &str = "the inventory's qemu entry is unread: ";
const UNBOUNDED: &str =
    "the magnitude of the run deadline's least bound lies past the largest double";

/// Each recorded row that gives a fault, by its group and name in the document's order, with the
/// fault's sentence formed by concatenating the third and fourth fields.
const FAULTS: [(&str, &str, &str, &str); 36] = [
    (
        "host_gaps",
        "an asan basis with a text host",
        HOST,
        " holds 'stub', where a record is required",
    ),
    (
        "host_gaps",
        "an asan basis with a null host",
        HOST,
        " holds None, where a record is required",
    ),
    (
        "host_gaps",
        "an asan basis with a list host",
        HOST,
        " holds list, where a record is required",
    ),
    (
        "host_gaps",
        "an asan basis with a host with no machine",
        HOST,
        ".machine is absent, where a value is required",
    ),
    (
        "host_gaps",
        "an asan basis with a host with no runners",
        HOST,
        ".runners is absent, where a list is required",
    ),
    (
        "host_gaps",
        "an asan basis with a host with no accelerator",
        HOST,
        ".accel is absent, where a value is required",
    ),
    (
        "host_gaps",
        "an asan basis with a host whose runners are a number",
        HOST,
        ".runners holds 2, where a list is required",
    ),
    (
        "host_gaps",
        "an asan basis with a host whose runners are null",
        HOST,
        ".runners holds None, where a list is required",
    ),
    (
        "host_gaps",
        "an asan basis whose runners are a text",
        HOST,
        ".runners holds 'kestrike-heavy-1', where a list is required",
    ),
    (
        "host_gaps",
        "an asan basis whose runners are a text and a null runner",
        HOST,
        ".runners holds 'kestrike-heavy-1', where a list is required",
    ),
    (
        "host_gaps",
        "an asan basis whose runners are a record",
        HOST,
        ".runners holds dict, where a list is required",
    ),
    ("inventory states", "absent", UNREAD, "no such file"),
    (
        "inventory states",
        "not json",
        UNREAD,
        "expected a key at byte 1",
    ),
    (
        "inventory states",
        "no qemu",
        UNREAD,
        "the inventory holds no qemu entry",
    ),
    (
        "inventory states",
        "a list document",
        UNREAD,
        "the inventory is no record",
    ),
    (
        "inventory states",
        "qemu not a record",
        ENTRY,
        " holds list, where a record is required",
    ),
    (
        "inventory states",
        "no namespace case and no drain",
        ENTRY,
        ".member_drain_seconds is absent, where an integer is required",
    ),
    (
        "inventory states",
        "cases a record",
        ENTRY,
        ".namespace_cases holds dict, where a list is required",
    ),
    (
        "inventory states",
        "cases a text",
        ENTRY,
        ".namespace_cases holds 'ab', where a list is required",
    ),
    (
        "inventory states",
        "cases an empty record",
        ENTRY,
        ".namespace_cases holds dict, where a list is required",
    ),
    (
        "inventory states",
        "cases an empty text",
        ENTRY,
        ".namespace_cases holds '', where a list is required",
    ),
    (
        "inventory states",
        "a case with no deadline",
        ENTRY,
        ".namespace_cases[0].deadline_seconds is absent, where an integer is required",
    ),
    (
        "inventory states",
        "a case that is no record",
        ENTRY,
        ".namespace_cases[0] holds 30, where a record is required",
    ),
    (
        "inventory states",
        "a text deadline",
        ENTRY,
        ".namespace_cases[0].deadline_seconds holds '30', where an integer is required",
    ),
    (
        "inventory states",
        "a float deadline",
        ENTRY,
        ".namespace_cases[0].deadline_seconds holds 30.5, where an integer is required",
    ),
    (
        "inventory states",
        "a boolean deadline",
        ENTRY,
        ".namespace_cases[0].deadline_seconds holds True, where an integer is required",
    ),
    (
        "inventory states",
        "no drain",
        ENTRY,
        ".member_drain_seconds is absent, where an integer is required",
    ),
    (
        "inventory states",
        "a text drain",
        ENTRY,
        ".member_drain_seconds holds '10', where an integer is required",
    ),
    (
        "inventory states",
        "a float drain",
        ENTRY,
        ".member_drain_seconds holds 10.0, where an integer is required",
    ),
    (
        "inventory states",
        "a deadline of 400 digits",
        UNBOUNDED,
        "",
    ),
    (
        "inventory states",
        "members of 4300 digits that leave one",
        UNBOUNDED,
        "",
    ),
    (
        "inventory states",
        "a deadline of 400 digits under float seconds",
        UNBOUNDED,
        "",
    ),
    (
        "inventory states",
        "a handshake gap ahead of an unreadable inventory",
        UNREAD,
        "no such file",
    ),
    (
        "inventory states",
        "a handshake gap ahead of an inventory with no qemu",
        UNREAD,
        "the inventory holds no qemu entry",
    ),
    (
        "inventory states",
        "a handshake gap ahead of a deadline of 400 digits",
        UNBOUNDED,
        "",
    ),
    (
        "least bound",
        "a float deadline of 400 digits",
        UNBOUNDED,
        "",
    ),
];

/// A row gives the recorded list, or the sentence [`FAULTS`] holds for it where Python raised or a
/// stated difference of shape stands; the fault is `Fault::Unbounded` exactly when the recorded
/// exception starts with `OverflowError`. A row whose difference starts with `Text::repr` gives
/// Python's list with the code point written as itself. The rows that fault are exactly the rows of
/// `FAULTS`, in its order.
#[test]
fn every_recorded_row_gives_the_recorded_list_or_a_fault_where_python_raised() {
    let rows = rows();
    assert_eq!(rows.len(), 349, "the recorded rows");
    let mut faulted = Vec::new();
    for row in &rows {
        let (found, _) = outcome(row);
        let at = format!("{} / {} / {}", row.group, row.name, row.function);
        let repr_difference = row
            .difference
            .as_ref()
            .is_some_and(|difference| difference.to_string().starts_with("Text::repr"));
        match (&row.returned, &row.raised) {
            (Some(list), None) if row.difference.is_none() => {
                assert_eq!(found.as_ref(), Ok(list), "{at}");
            }
            (Some(list), None) if repr_difference => {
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
            (Some(_), None) | (None, Some(_)) => {
                let fault = found.expect_err(&at);
                let overflowed = row
                    .raised
                    .as_ref()
                    .is_some_and(|raised| raised.to_string().starts_with("OverflowError"));
                assert_eq!(
                    matches!(fault, Fault::Unbounded { .. }),
                    overflowed,
                    "{at}: {fault}"
                );
                faulted.push((
                    row.group.to_string(),
                    row.name.to_string(),
                    fault.to_string(),
                ));
            }
            _ => panic!("{at} holds a list or an exception"),
        }
    }
    let expected: Vec<(String, String, String)> = FAULTS
        .iter()
        .map(|(group, name, head, tail)| {
            (
                (*group).to_owned(),
                (*name).to_owned(),
                format!("{head}{tail}"),
            )
        })
        .collect();
    assert_eq!(faulted, expected);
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
    const GROUP: &str =
        "the_run_deadline_covers_the_namespace_members_after_the_measured_binder_checks";
    let whole = |value: Option<&Value>| match value {
        Some(Value::Integer(integer)) => integer.to_string().parse::<u64>().expect("small"),
        other => panic!("a recorded row holds an integer, not {other:?}"),
    };
    let written = |name: &str, member: &str, key: &str| {
        let row = rows()
            .into_iter()
            .find(|row| row.group == GROUP && row.name == name && row.function == "deadline_gaps")
            .unwrap_or_else(|| panic!("the row {name} is recorded"));
        whole(object(row.arg(member), member).get(key))
    };
    let seconds = written("the least run deadline", "measured", "run_seconds");
    let (deadlines, drain) = committed_members();
    let members: u64 = deadlines.iter().map(|seconds| seconds + drain).sum();
    let least = (seconds * 10 + members).div_ceil(60);
    let without_drains = (seconds * 10 + deadlines.iter().sum::<u64>()).div_ceil(60);
    assert!(least > without_drains, "the members' drains move the bound");
    assert_eq!(
        written("the least run deadline", "deadlines", "run_minutes"),
        least
    );
    assert_eq!(
        written("one minute below", "deadlines", "run_minutes"),
        least - 1
    );
    check_writer_rows(
        GROUP,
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

/// The deadline rule calls the caller's function once for a `qemu` basis whose `run_minutes` is an
/// integer above 0, and never for another row. The two `qemu` rows differ in `run_minutes` alone and
/// reference the same missing inventory: the zero-minute row returns its list without reading the
/// inventory, and the row of the lane's minutes reads once and faults.
#[test]
fn the_inventory_is_read_once_behind_a_positive_run_deadline_of_the_guest_lane_and_never_else() {
    let (mut read, mut unread) = (0, 0);
    let rows = rows();
    for row in rows.iter().filter(|row| row.function == "deadline_gaps") {
        let positive_run = match row.arg("deadlines") {
            Value::Object(deadlines) => matches!(
                deadlines.get("run_minutes"),
                Some(Value::Integer(minutes)) if !minutes.to_string().starts_with(['-', '0'])
            ),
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
    let pair = |name: &str| {
        let row = rows
            .iter()
            .find(|row| row.name == name && row.function == "deadline_gaps")
            .unwrap_or_else(|| panic!("the row {name} is recorded"));
        let Value::Object(deadlines) = row.arg("deadlines") else {
            panic!("the row {name} holds a record of deadlines");
        };
        let mut others = deadlines.clone();
        others.remove("run_minutes");
        let (found, calls) = outcome(row);
        (
            row.arg("measured"),
            row.arg("inventory"),
            others,
            found.is_ok(),
            calls,
        )
    };
    let (measured, inventory, others, listed, calls) =
        pair("qemu run minutes zero reads no inventory");
    assert_eq!((listed, calls), (true, 0));
    assert_eq!(pair("absent"), (measured, inventory, others, false, 1));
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

#[test]
fn every_domain_has_its_deadlines_and_every_deadline_a_factor() {
    for (domain, names) in super::DEADLINES {
        assert_eq!(domain.deadlines(), names);
        assert_eq!(Domain::from_name(domain.name()), Some(domain));
        for name in names {
            let factors = super::FACTORS
                .iter()
                .filter(|(deadline, _)| *deadline == name);
            assert_eq!(factors.count(), 1, "{name}");
        }
    }
    assert_eq!(
        super::DEADLINES.map(|(domain, _)| domain),
        [Domain::Asan, Domain::Qemu]
    );
    assert_eq!(Domain::from_name("ASAN"), None);
}

/// A numerator below 2⁵³ is an exact double, and the division of two exact doubles rounds the exact
/// quotient once, so `numerator as f64 / 60.0` is the double the long division must give.
#[test]
fn the_quotient_of_an_exact_numerator_is_the_one_rounded_division() {
    let spread = (1..=100_000_u64).map(|step| step * 90_071_992_547 + 13);
    for numerator in (1..=100_000_u64).chain(spread) {
        assert!(numerator < 1 << 53);
        let found = super::deadline::nearest_quotient(&Integer::from(numerator), 60);
        assert_eq!(
            found.to_bits(),
            (numerator as f64 / 60.0).to_bits(),
            "{numerator}"
        );
    }
}
