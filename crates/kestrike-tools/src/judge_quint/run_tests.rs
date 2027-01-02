//! The cases hold the run rules to values worked by hand: which variables name a run, which names are
//! a host run's, the second a name states, the window that second opens, and a producer path's form.
//!
//! [`HOST`] states 2026-12-04T11:23:07, so its window runs from 11:18:07, five minutes ahead of it,
//! through 21:28:07, 600 and five minutes behind it.

use super::run::{
    Run, RunKind, check_start, host_run_name, minted, named_run, producer_path, run_record,
    shard_name, shard_run,
};
use crate::genmc::refusal::{Code, Refusal};
use crate::json::{self, Value};
use crate::text::Text;

const HOST: &str = "host-20261204T112307Z-9f2c61ab";
const HOST_SECOND: i64 = 1_796_383_387;

fn started_under(values: [Option<&str>; 3]) -> Result<Run, Refusal> {
    let [id, attempt, host] = values.map(|value| value.map(Text::from));
    shard_run(id.as_ref(), attempt.as_ref(), host.as_ref())
}

fn github() -> Run {
    started_under([Some("42"), Some("3"), None]).expect("a GitHub run")
}

fn host(name: &str) -> Run {
    started_under([None, None, Some(name)]).unwrap_or_else(|refusal| panic!("{name}: {refusal:?}"))
}

/// The reason of a refusal, which every rule of this module gives as a tool failure.
fn reason<T: std::fmt::Debug>(ended: Result<T, Refusal>) -> String {
    let refusal = ended.expect_err("a refusal");
    let held = (refusal.code(), refusal.completion());
    assert_eq!(held, (Code::ToolFailure, "tool failure"), "{refusal:?}");
    refusal.reason().to_owned()
}

fn parsed(text: &str) -> Value {
    json::parse_unique(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

#[test]
fn each_kind_of_run_is_read_from_its_own_variables() {
    let long = "9".repeat(50);
    for (id, attempt) in [("42", "3"), ("1", "10"), (long.as_str(), long.as_str())] {
        let run = started_under([Some(id), Some(attempt), None]).unwrap();
        assert_eq!(run.kind(), RunKind::Github { id, attempt });
    }
    let run = host(HOST);
    let RunKind::Host(named) = run.kind() else {
        panic!("a host run: {run:?}");
    };
    assert_eq!((named.name(), named.second()), (HOST, HOST_SECOND));
}

#[test]
fn an_environment_that_names_no_run_is_refused_with_both_ways_to_name_one() {
    let none = "Quint shards require a GitHub run and attempt in GITHUB_RUN_ID and \
                GITHUB_RUN_ATTEMPT, or a host run's name in QUINT_HOST_RUN, which \
                `bash scripts/tool.sh judge-quint host-run` mints";
    let other = [
        None,
        Some(""),
        Some("0"),
        Some("03"),
        Some("3a"),
        Some("4x2"),
        Some("-3"),
        Some("3\n"),
        Some("\u{663}"),
        Some(HOST),
    ];
    for value in other {
        for values in [[value, Some("3"), None], [Some("42"), value, None]] {
            assert_eq!(reason(started_under(values)), none, "{values:?}");
        }
    }
}

#[test]
fn an_environment_that_names_a_run_of_each_kind_is_refused() {
    for (id, attempt, beside) in [
        (Some("42"), None, "GITHUB_RUN_ID"),
        (Some(""), None, "GITHUB_RUN_ID"),
        (None, Some("3"), "GITHUB_RUN_ATTEMPT"),
        (
            Some("42"),
            Some("3"),
            "GITHUB_RUN_ID and GITHUB_RUN_ATTEMPT",
        ),
    ] {
        let sentence = format!("Quint shards name one run: QUINT_HOST_RUN is set beside {beside}");
        assert_eq!(reason(started_under([id, attempt, Some(HOST)])), sentence);
    }
}

/// A name is `host-`, a second as `YYYYMMDDTHHMMSS`, `Z-` and eight lower-case hexadecimal digits.
#[test]
fn a_value_of_another_form_in_the_host_variable_is_refused() {
    for name in [
        "",
        "42",
        "host-20261204T112307Z-9F2C61AB",
        "host-20261204T112307Z-9f2c61a",
        "host-20261204T112307Z-9f2c61abc",
        "host-20261204T112307Z-9f2c61ag",
        "host-20261204T112307-9f2c61ab",
        "host-20261204112307Z-9f2c61ab",
        "host-20261204t112307Z-9f2c61ab",
        "host-20261204T112307z-9f2c61ab",
        "host-2026124T112307Z-9f2c61ab",
        " host-20261204T112307Z-9f2c61ab",
        "Host-20261204T112307Z-9f2c61ab",
    ] {
        let sentence = format!("QUINT_HOST_RUN holds '{name}', which is no host run's name");
        assert_eq!(reason(started_under([None, None, Some(name)])), sentence);
        assert_eq!(minted(&name.into()), None, "{name}");
    }
    let sentence = r"QUINT_HOST_RUN holds 'a\n', which is no host run's name";
    assert_eq!(reason(started_under([None, None, Some("a\n")])), sentence);
}

/// The first and the last name are those whose whole window lies in the years 1 to 9999.
#[test]
fn a_name_states_its_second_where_that_second_and_its_window_lie_in_the_calendar() {
    for (stated, second) in [
        ("19700101T000000", 0),
        ("19691231T235959", -1),
        ("20240229T000000", 1_709_164_800),
        ("20000229T120000", 951_825_600),
        ("20261204T235959", HOST_SECOND + 45_412),
        ("00010101T000500", -62_135_596_500),
        ("99991231T135459", 253_402_264_499),
    ] {
        let name = format!("host-{stated}Z-00000000");
        assert_eq!(minted(&name.as_str().into()), Some(second), "{name}");
    }
    for stated in [
        "20260229T000000",
        "19000229T120000",
        "20261301T000000",
        "20260001T000000",
        "20260431T000000",
        "20260400T000000",
        "00000101T000500",
        "20261204T240000",
        "20261204T116000",
        "20261204T112360",
        "00010101T000459",
        "99991231T135500",
    ] {
        let name = format!("host-{stated}Z-00000000");
        assert_eq!(minted(&name.as_str().into()), None, "{name}");
    }
}

/// `host_run_name` spells a year of four digits, so it names no second outside the years 1000 to
/// 9999. The last name it gives lies past the window that [`minted`] admits.
#[test]
fn a_host_run_s_name_is_minted_from_its_second_and_four_random_bytes() {
    for (second, random, name) in [
        (HOST_SECOND, [0x9f, 0x2c, 0x61, 0xab], HOST),
        (HOST_SECOND, [0, 0, 0, 42], "host-20261204T112307Z-0000002a"),
        (-1, [0; 4], "host-19691231T235959Z-00000000"),
        (-30_610_224_000, [0; 4], "host-10000101T000000Z-00000000"),
    ] {
        assert_eq!(host_run_name(second, random).as_deref(), Some(name));
        assert_eq!(minted(&name.into()), Some(second), "{name}");
    }
    let last = host_run_name(253_402_300_799, [0; 4]).expect("a second of the year 9999");
    assert_eq!(last, "host-99991231T235959Z-00000000");
    assert_eq!(minted(&last.as_str().into()), None);
    for outside in [-30_610_224_001, 253_402_300_800] {
        assert_eq!(host_run_name(outside, [0; 4]), None, "{outside}");
    }
}

#[test]
fn a_shard_s_artifact_is_named_for_its_index_and_its_run() {
    let named = "quint-shard-1-host-20261204T112307Z-9f2c61ab";
    assert_eq!(shard_name(0, &github()), "quint-shard-0-42-3");
    assert_eq!(shard_name(10, &github()), "quint-shard-10-42-3");
    assert_eq!(shard_name(1, &host(HOST)), named);
}

/// The kind of a run gives its shards: the two that the workflow starts for a GitHub run, and
/// eight for a host run. A run holds an index to its own list and names the index, its kind and
/// its count where it has no such shard: index 2 of a GitHub run, index 8 of a host run, and a
/// negative or a long index of either. A list of two for a host run, or of eight for a GitHub
/// run, fails here.
#[test]
fn the_kind_of_a_run_gives_its_shards_and_holds_an_index_to_them() {
    let index = |spelled: &str| match parsed(spelled) {
        Value::Integer(index) => index,
        other => panic!("{other:?} is no integer"),
    };
    let rows: [(Run, &str, &[usize]); 2] = [
        (github(), "GitHub", &[0, 1]),
        (host(HOST), "host", &[0, 1, 2, 3, 4, 5, 6, 7]),
    ];
    for (run, kind, shards) in rows {
        assert_eq!(run.shards(), shards, "a {kind} run");
        for shard in shards {
            let held = run.shard(&index(&shard.to_string()));
            assert_eq!(held.ok(), Some(*shard), "a {kind} run");
        }
        let count = shards.len();
        let next = count.to_string();
        for spelled in [next.as_str(), "-1", "16", "18446744073709551616"] {
            assert_eq!(
                reason(run.shard(&index(spelled))),
                format!("Quint shard {spelled} is none of the {count} shards of a {kind} run")
            );
        }
    }
}

/// A record that lacks `ci` or `host` reads as one whose variables of that member are null.
#[test]
fn a_record_s_run_members_are_written_for_a_run_and_read_from_a_record() {
    let github_record = r#"{"ci": {"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "3"}, "host": {"QUINT_HOST_RUN": null}}"#;
    let host_record = r#"{"ci": {"GITHUB_RUN_ID": null, "GITHUB_RUN_ATTEMPT": null}, "host": {"QUINT_HOST_RUN": "host-20261204T112307Z-9f2c61ab"}}"#;
    let nothing = r#"{"ci": {"GITHUB_RUN_ID": null, "GITHUB_RUN_ATTEMPT": null}, "host": {"QUINT_HOST_RUN": null}}"#;
    assert_eq!(json::line(&run_record(&github())), github_record);
    assert_eq!(json::line(&run_record(&host(HOST))), host_record);
    let read = |record: &str| {
        let Value::Object(record) = parsed(record) else {
            panic!("a record is an object: {record}");
        };
        json::line(&named_run(&record))
    };
    assert_eq!(read("{}"), nothing);
    assert_eq!(
        read(&github_record.replacen('{', r#"{"date": "x", "#, 1)),
        github_record
    );
    let ci = r#"{"ci": {"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "3"}, "index": 1}"#;
    assert_eq!(read(ci), github_record);
    let ci = r#"{"GITHUB_RUN_ID": null, "GITHUB_RUN_ATTEMPT": null}"#;
    let host = r#"{"QUINT_HOST_RUN": null}"#;
    let job = r#"{"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "3", "GITHUB_JOB": "quint"}"#;
    let named = r#"{"QUINT_HOST_RUN": null, "GITHUB_JOB": "quint"}"#;
    for (name, member, held) in [
        ("host", host, "7"),
        ("host", host, "null"),
        ("host", host, named),
        ("ci", ci, "null"),
        ("ci", ci, job),
        (
            "ci",
            ci,
            r#"{"GITHUB_RUN_ID": 42, "GITHUB_RUN_ATTEMPT": 3}"#,
        ),
        ("ci", ci, "{}"),
    ] {
        let record = format!(r#"{{"{name}": {held}}}"#);
        assert_eq!(read(&record), nothing.replace(member, held), "{record}");
    }
}

#[test]
fn a_producer_path_is_a_normalized_absolute_text() {
    for path in [
        "/",
        "/work",
        "/work/producer/quint",
        "/w/.quint/..a",
        "/a b/\u{e9}",
    ] {
        let value = Value::String(path.into());
        assert_eq!(producer_path(&value), Ok(Text::from(path)));
    }
    for path in [
        "",
        "1/quint",
        "//work/quint",
        "/work//quint",
        "/work/quint/",
        "/work/./quint",
        "/work/x/../quint",
        "/..",
    ] {
        let sentence = format!("Quint producer path is not normalized: '{path}'");
        assert_eq!(reason(producer_path(&Value::String(path.into()))), sentence);
    }
    for (value, written) in [
        ("null", "None"),
        ("7", "7"),
        (r#"["/work"]"#, "['/work']"),
        (r#""/work\n""#, r"'/work\n'"),
        (r#""/work\r""#, r"'/work\r'"),
        (r#""/wo\u0000rk""#, r"'/wo\x00rk'"),
    ] {
        let sentence = format!("Quint producer path is invalid: {written}");
        assert_eq!(reason(producer_path(&parsed(value))), sentence);
    }
}

fn checked(date: &Value) -> Result<(), Refusal> {
    let run = host(HOST);
    let RunKind::Host(named) = run.kind() else {
        panic!("a host run: {run:?}");
    };
    check_start(1, date, named)
}

/// Each pair is a start at an end of the window and the start one step outside it, so the first
/// states that instant exactly in its form: with a fraction, with another separator, under an
/// offset of hours, of seconds and of a fraction.
#[test]
fn a_start_is_admitted_through_both_ends_of_the_window_its_run_s_name_opens() {
    for (inside, outside) in [
        ("2026-12-04T11:18:07+00:00", "2026-12-04T11:18:06+00:00"),
        ("2026-12-04T21:28:07+00:00", "2026-12-04T21:28:08+00:00"),
        (
            "2026-12-04T11:18:07.000000+00:00",
            "2026-12-04T11:18:06.999999+00:00",
        ),
        (
            "2026-12-04T21:28:07.000+00:00",
            "2026-12-04T21:28:07.001+00:00",
        ),
        (
            "2026-12-04T21:28:07:000000+00:00",
            "2026-12-04T21:28:07:000001+00:00",
        ),
        ("2026-12-04 11:18:07-00:00", "2026-12-04 11:18:06-00:00"),
        (
            "2026-12-04\u{e9}11:18:07+00:00",
            "2026-12-04\u{e9}11:18:06+00:00",
        ),
        (
            "2026-12-04\u{20ac}11:18:07+00:00",
            "2026-12-04\u{20ac}11:18:06+00:00",
        ),
        (
            "2026-12-04\u{1f600}11:18:07+00:00",
            "2026-12-04\u{1f600}11:18:06+00:00",
        ),
        ("2026-12-04T11:18:07x+00:00", "2026-12-04T11:18:06x+00:00"),
        ("2026-12-04T11:18:07.+00:00", "2026-12-04T11:18:06.+00:00"),
        ("2026-12-04T11:19+00:00", "2026-12-04T11:18+00:00"),
        ("2026-12-04T21+00:00", "2026-12-04T22+00:00"),
        ("2026-12-04T21.000+00:00", "2026-12-04T22.000+00:00"),
        ("2026-12-04T21:28.007+00:00", "2026-12-04T21:29.007+00:00"),
        ("2026-12-04T06:18:07-05:00", "2026-12-04T06:18:06-05:00"),
        ("2026-12-05T07:03:07+09:35", "2026-12-05T07:03:08+09:35"),
        (
            "2026-12-04T16:48:22+05:30:15",
            "2026-12-04T16:48:21+05:30:15",
        ),
        (
            "2026-12-04T11:18:08.000001+00:00:01.000001",
            "2026-12-04T11:18:08.000000+00:00:01.000001",
        ),
        (
            "2026-12-04T11:18:05.999999-00:00:01.000001",
            "2026-12-04T11:18:05.999998-00:00:01.000001",
        ),
        (
            "2026-12-04T11:18:07+00:00:00.999999",
            "2026-12-04T11:18:06+00:00:00.999999",
        ),
        ("2026-12-05T10:18:07+22:60", "2026-12-05T10:18:06+22:60"),
        (
            "2026-12-05T11:18:06+23:59:59",
            "2026-12-05T11:18:05+23:59:59",
        ),
    ] {
        assert_eq!(checked(&Value::String(inside.into())), Ok(()), "{inside}");
        let sentence = format!(
            "Quint shard 1's runner started at {outside}, outside the 600 minutes behind the second \
             its run's name {HOST} states and the 5-minute clock slack"
        );
        assert_eq!(reason(checked(&Value::String(outside.into()))), sentence);
    }
    let surrogate = parsed(r#""2026-12-04\ud80011:18:07+00:00""#);
    assert_eq!(checked(&surrogate), Ok(()));
}

#[test]
fn a_start_that_is_no_time_with_an_offset_is_refused() {
    let quoted = |text: &str| format!("\"{text}\"");
    let texts = [
        "",
        "yesterday",
        "2026-12-04",
        "2026-12-04T11:24:07",
        "2026-12-04T11:24:07Z",
        "2026-12-04T11:24:07+0000",
        "2026-12-04T11:24:07+00",
        "2026-12-04T11:24:07+00:0a",
        "2026-12-04T11:24:07+24:00",
        "2026-12-04T11:24:07-23:60",
        "2026-12-04T11:24:07+00:00:00.123",
        "2026-12-04T11:24:07+05:30:",
        "2026-12-04T11:24:07+05x30",
        "2026-12-04T11:24:07+05:30x15",
        " 2026-12-04T11:24:07+00:00",
        r"2026-12-04T11:24:07+00:00\n",
        "2026-12-04T11x24:07+00:00",
        "2026-12-04T11:24x07+00:00",
        "2026-12-04T11:24:07.1234+00:00",
        "2026-12-04T11-24-07+00:00",
        "2026-12-04T1124:07+00:00",
        "2026-12-04T24:00:00+00:00",
        "2026-12-04T11:60:07+00:00",
        "2026-12-04T11:24:60+00:00",
        "2026/12-04T11:24:07+00:00",
        "2026-12/04T11:24:07+00:00",
        "2026-13-04T11:24:07+00:00",
        "2026-02-29T11:24:07+00:00",
        "0000-12-04T11:24:07+00:00",
        "202a-12-04T11:24:07+00:00",
    ];
    let texts = texts.map(|text| (quoted(text), format!("'{text}'")));
    let others = [
        ("null", "None"),
        ("1796383447", "1796383447"),
        ("true", "True"),
    ];
    let others = others.map(|(value, written)| (value.to_owned(), written.to_owned()));
    for (value, written) in texts.into_iter().chain(others) {
        let sentence = format!(
            "Quint shard 1's results record the start {written}, no time with a UTC offset"
        );
        assert_eq!(reason(checked(&parsed(&value))), sentence);
    }
}
