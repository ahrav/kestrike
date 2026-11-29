//! The case of a start the deleted template's listing names after the run lost the start's reply:
//! each row runs an episode whose start no reply acknowledged, so the section holds the start's
//! token and the status `FAILED_TO_INJECT`, then binds the row's listing. The rows that set the
//! status `CONTROLLER_LOST` or an earlier unconfirmed experiment before the binding stand beside
//! the function, where the episode's section can be set.

use kestrike_tools::json::{Text, Value};

use crate::fis_support::calls::Reply;
use crate::fis_support::deletion::{experiment, foreign, stop, stopped};
use crate::fis_support::episode::{CREATED, Scene, T0, create, describes, start, volume};
use crate::fis_support::value;

/// A row: the listing built from the start's token, the stop's reply, then the ID
/// bound, the run status, the abort and the IDs stopped.
struct Row {
    name: &'static str,
    listing: fn(&str) -> Vec<Value>,
    reply: Option<&'static str>,
    bound: Option<&'static str>,
    status: &'static str,
    abort: Option<&'static str>,
    stops: &'static [&'static str],
}

/// The controller's start `EXP1` under the token, its state's status the JSON `status`.
fn mine(token: &str, status: &str) -> Value {
    value(&format!(
        r#"{{"id": "EXP1", "state": {{"status": {status}}}, "tags": {{"request": "{token}"}}}}"#
    ))
}

/// FIS's acceptance of a stop.
const ACCEPTED: Option<&str> = Some(r#"{"experiment": {}}"#);

const ROWS: [Row; 13] = [
    Row {
        name: "a live start",
        listing: |token| vec![foreign(), experiment("EXP1", "running", token)],
        reply: ACCEPTED,
        bound: Some("EXP1"),
        status: "HALTED",
        abort: Some("issued"),
        stops: &["EXP1"],
    },
    Row {
        name: "a live start whose stop is refused",
        listing: |token| vec![experiment("EXP1", "initiating", token)],
        reply: None,
        bound: Some("EXP1"),
        status: "HALTED",
        abort: Some("refused"),
        stops: &["EXP1"],
    },
    Row {
        name: "a live start whose stop has an empty reply",
        listing: |token| vec![experiment("EXP1", "running", token)],
        reply: Some("{}"),
        bound: Some("EXP1"),
        status: "HALTED",
        abort: Some("refused"),
        stops: &["EXP1"],
    },
    Row {
        name: "a completed start",
        listing: |token| vec![experiment("EXP1", "completed", token)],
        reply: ACCEPTED,
        bound: Some("EXP1"),
        status: "COMPLETED",
        abort: None,
        stops: &[],
    },
    Row {
        name: "a failed start",
        listing: |token| vec![experiment("EXP1", "failed", token)],
        reply: ACCEPTED,
        bound: Some("EXP1"),
        status: "FAILED_TO_INJECT",
        abort: None,
        stops: &[],
    },
    Row {
        name: "a stopped start",
        listing: |token| vec![experiment("EXP1", "stopped", token)],
        reply: ACCEPTED,
        bound: Some("EXP1"),
        status: "HALTED",
        abort: None,
        stops: &[],
    },
    Row {
        name: "a start whose status is a list",
        listing: |token| vec![mine(token, r#"["completed"]"#)],
        reply: ACCEPTED,
        bound: Some("EXP1"),
        status: "HALTED",
        abort: Some("issued"),
        stops: &["EXP1"],
    },
    Row {
        name: "a start whose status is an object",
        listing: |token| vec![mine(token, r#"{"status": "completed"}"#)],
        reply: ACCEPTED,
        bound: Some("EXP1"),
        status: "HALTED",
        abort: Some("issued"),
        stops: &["EXP1"],
    },
    Row {
        name: "a start whose status is null",
        listing: |token| vec![mine(token, "null")],
        reply: ACCEPTED,
        bound: Some("EXP1"),
        status: "HALTED",
        abort: Some("issued"),
        stops: &["EXP1"],
    },
    Row {
        name: "no start under the token",
        listing: |_| vec![foreign()],
        reply: ACCEPTED,
        bound: None,
        status: "FAILED_TO_INJECT",
        abort: None,
        stops: &[],
    },
    Row {
        name: "two starts under the token",
        listing: |token| {
            vec![
                experiment("EXP1", "running", token),
                experiment("EXP2", "running", token),
            ]
        },
        reply: ACCEPTED,
        bound: None,
        status: "FAILED_TO_INJECT",
        abort: None,
        stops: &[],
    },
    Row {
        name: "one start listed twice",
        listing: |token| {
            vec![
                experiment("EXP1", "running", token),
                experiment("EXP1", "running", token),
            ]
        },
        reply: ACCEPTED,
        bound: None,
        status: "FAILED_TO_INJECT",
        abort: None,
        stops: &[],
    },
    Row {
        name: "a start whose ID holds a NUL",
        listing: |token| {
            vec![value(&format!(
                r#"{{"id": "EXP\u00001", "state": {{"status": "running"}}, "tags": {{"request": "{token}"}}}}"#
            ))]
        },
        reply: ACCEPTED,
        bound: Some("EXP\u{0}1"),
        status: "HALTED",
        abort: Some("refused"),
        stops: &["EXP\u{0}1"],
    },
];

/// A start first listed after the template's deletion is the controller's where exactly one
/// listed experiment carries its token: the section names it, its listed state sets the run status,
/// a live one is asked to stop once, a stop whose reply is empty is refused, and its end stays
/// unconfirmed. A listed status that is no string names no ended state, so the start counts as
/// live and is asked to stop. No match, two matches and one start listed twice bind nothing and
/// send nothing; another principal's experiment beside the start gets no stop while the start gets
/// its own. A start whose ID holds a NUL is bound, and its stop, whose words no argument can carry,
/// gets no reply and is refused; the fake plane answers no call whose words hold a NUL.
#[test]
fn a_late_listed_start_is_bound_only_by_one_match_of_its_token() {
    for row in ROWS {
        let mut scene = Scene::new("late-start", "fis-read-latency");
        let eligible = volume(&[]);
        scene.replies(vec![
            describes(&eligible),
            describes(&eligible),
            create(Some(CREATED), 0.0),
            describes(&eligible),
            start(None, 5.0),
        ]);
        scene.ready_at(T0 + 0.01, 1);
        let ended = scene.behind(
            |_| -> Vec<Reply> {
                row.stops
                    .iter()
                    .filter(|id| !id.contains('\0'))
                    .map(|id| stop(id, row.reply))
                    .collect()
            },
            |episode, plane, record, run| {
                let listing = (row.listing)(&run.text("start_token"));
                episode.late_start(plane, record, &listing)
            },
        );
        let name = row.name;
        assert_eq!(
            ended.run.text("status"),
            "FAILED_TO_INJECT",
            "{name}: the run lost its start"
        );
        let bound = ended.outcome.as_ref().expect("the listing is read");
        assert_eq!(
            bound.as_ref().map(ToString::to_string).as_deref(),
            row.bound,
            "{name}"
        );
        let stops: Vec<Vec<String>> = row.stops.iter().map(|id| stopped(id)).collect();
        assert_eq!(scene.named("stop-experiment"), stops, "{name}");
        let text = |words: &str| Value::String(Text::from(words));
        assert_eq!(
            (
                ended.get("experiment_id").cloned(),
                ended.text("status"),
                ended.get("abort").cloned()
            ),
            (
                row.bound.map(text),
                row.status.to_owned(),
                Some(row.abort.map_or(Value::Null, text))
            ),
            "{name}"
        );
        assert_eq!(
            ended.get("unconfirmed_experiments").cloned(),
            row.bound.map(|id| Value::Array(vec![text(id)])),
            "{name}"
        );
        assert_eq!(
            ended.get("fault_end_unconfirmed").cloned(),
            row.bound.map(|_| Value::Bool(true)),
            "{name}"
        );
        assert_eq!(scene.plane.calls.left(), 0, "{name}");
    }
}
