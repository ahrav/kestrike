//! The defects that one role's lane receipt records against the manifest, recomputed from what the
//! receipt holds: the platform row the receipt names, then the receipt's identity, build, retries and the
//! inputs its cases share, then each declared case in the manifest's order.
//!
//! The pass uses Python's value semantics. If a read raises in Python, the pass returns that read's
//! [`Text`] fault and drops every defect it found before the read. The one exception is a summary text
//! whose parse refuses a line ahead of the line where Python raises: the parse stops at the refusal, so
//! the summary reads as no passing summary.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::constants::{CHANNEL, OBSERVER_SECONDS};
use super::record::{
    PATH_INPUTS, acknowledged_exchange, case_arguments, declared_inputs_differ, difference,
    function_gap, keyed, listed, mappings_identity, member, object_or_empty, ordinal,
    platform_defect, recorded_row, shaped, sorted, string,
};
use super::shape::{self, Fault, Item};
use crate::json::{self, Integer, Object, Value};
use crate::python::{equal, iterated, less, repr, same, str_of, truthy};
use crate::selector;
use crate::text::{Text, text};

/// The seconds a case's duration limit adds to its deadline for the supervisor's poll, ahead of
/// [`OBSERVER_SECONDS`].
const POLL: f64 = 0.05;

/// The recorded cases of a receipt that holds no `cases`.
static NO_CASES: Value = Value::Array(Vec::new());

/// The names of the two events a case that releases its binding prints, each with the digest of a
/// mappings record's bytes as its detail: the record the case selected its device from, and the
/// record its successful release consumed under the owner lock.
pub(super) const RELEASED_RECORDS: [&str; 2] = ["mappings-selected", "mappings-released"];

/// The defect of a case whose mappings file the lane's second read does not show as the first read
/// found it, without the case's name.
pub(super) const ENDED: &str =
    "names a mappings file that has another digest at the case's end than before it, or none";

/// The words that name a declared case's `inputs` in a fault.
const DECLARED_INPUTS: &str = "the declared case's `inputs`";

/// The members by which the lane says that it closed or stopped a case: its close writes the time
/// of its SIGTERM as `close_requested` and the outcome of the grace as `grace`, and its close, its
/// containment of an exit with survivors and its hold write the stop proof's line as `stopped`.
const LANE_CLOSED: [&str; 3] = ["close_requested", "grace", "stopped"];

/// The member by which the lane says why its read behind a case gave no digest, where a reading
/// stands ahead of the case: `absent` where its reader found no entry at the mappings path,
/// `refused` where the reader refused the file, and `failed` for every other read that gave no
/// facts. `Execution::case_body` of `hardware_run/case.rs` writes it into the case's entry, and
/// `Execution::after_case` into the case's exit event, which the judge's reads of a run's files
/// hold the entry's member to.
pub(super) const MAPPINGS_UNREAD: &str = "mappings_unread";

/// The one word of [`MAPPINGS_UNREAD`] under which a null `mappings_after` can pass.
const ABSENT: &str = "absent";

/// Whether `entry` holds the evidence of a release of the record whose digest is `digest`: for each
/// name of [`RELEASED_RECORDS`], exactly one `observed` event of that name whose `case` equals `id`,
/// with a `detail` equal to `digest`. An `observed` that is no array holds no event.
fn released_record(entry: &Object, id: &Value, digest: &Value) -> bool {
    let events: &[Value] = match entry.get("observed") {
        Some(Value::Array(events)) => events,
        _ => &[],
    };
    RELEASED_RECORDS.iter().all(|name| {
        let mut named = events.iter().filter_map(|event| match event {
            Value::Object(event)
                if matches!(event.get("name"), Some(Value::String(held)) if *held == *name)
                    && event.get("case").is_some_and(|case| equal(case, id)) =>
            {
                Some(event)
            }
            _ => None,
        });
        match (named.next(), named.next()) {
            (Some(event), None) => event
                .get("detail")
                .is_some_and(|detail| equal(detail, digest)),
            _ => false,
        }
    })
}

/// Whether the declared case's `inputs` hold `name` as they stand: a key of an object, an equal
/// item of an array, or a substring of a string.
fn holds(inputs: &Value, name: &str) -> Result<bool, Text> {
    shape::contains(inputs, name).map_err(|fault| shaped(DECLARED_INPUTS, &fault))
}

/// Whether `name` selects a mappings file for a case of `role` whose declared `inputs` are
/// `inputs`: the inputs hold the name, or it is a key of the role's `env`.
fn selects(role: &Object, inputs: &Value, name: &str) -> Result<bool, Text> {
    let pinned = matches!(role.get("env"), Some(Value::Object(env)) if env.get(name).is_some());
    Ok(holds(inputs, name)? || pinned)
}

/// `releases` returns the recorded `mappings.sha256` where the declared case `case` of `role` is a
/// release by its declaration and `entry`, its recorded case, holds its [`mappings_identity`], and
/// none for every other case. A case is a release by its declaration where it or the role's `env`
/// names `KESTRIKE_RELEASE_STATE_DIR` and neither names `KESTRIKE_MAPPINGS`. It is the one owner
/// of that condition: [`released`] of the pass calls it, and so do the judge's reads of a run's
/// files, which hold each such case to the observer's log, to the case's transcripts and to the
/// word of its run whatever `mappings_after` its entry records.
///
/// # Errors
///
/// `releases` returns a fault for a `case` without `inputs`, for `inputs` that cannot be tested
/// for a name, and each fault of [`mappings_identity`].
pub(super) fn releases<'e>(
    role: &Object,
    case: &Object,
    entry: &'e Object,
) -> Result<Option<&'e Value>, Text> {
    let inputs = member(case, "the declared case", "inputs")?;
    let [mappings, state_directory] = PATH_INPUTS;
    if selects(role, inputs, mappings)?
        || !selects(role, inputs, state_directory)?
        || !mappings_identity(entry)?
    {
        return Ok(None);
    }
    let recorded = shape::object(keyed(Some(entry), "mappings")).ok();
    Ok(Some(keyed(recorded, "sha256")))
}

/// `released` returns the recorded `mappings.sha256` where `entry`, the recorded case of the
/// declared case `case` in `role`, ends as a release by its own values, and none for every other
/// entry. An entry ends as a release where the case is a release by its declaration, by
/// [`releases`], its `mappings_after` is null, its [`MAPPINGS_UNREAD`] is the text [`ABSENT`] and
/// [`released_record`] finds the two events of that digest among its `observed`. It is the one
/// rule by which a null `mappings_after` of a case that names a mappings file is no defect:
/// [`recorded_defects`] passes such an entry. A null under another word, or under none, is the
/// null of a read the lane's reader refused or could not make, or of a receipt that does not
/// say which, and passes for no case.
///
/// # Errors
///
/// `released` returns each fault of [`releases`]. Where the case and the entry pass the tests of
/// [`releases`], `released` returns a fault for a `case` without `id`.
fn released<'e>(
    role: &Object,
    case: &Object,
    entry: &'e Object,
) -> Result<Option<&'e Value>, Text> {
    let Some(digest) = releases(role, case, entry)? else {
        return Ok(None);
    };
    let id = member(case, "the declared case", "id")?;
    let null = matches!(entry.get("mappings_after"), Some(Value::Null));
    let absent = matches!(entry.get(MAPPINGS_UNREAD), Some(Value::String(word)) if *word == ABSENT);
    Ok((null && absent && released_record(entry, id, digest)).then_some(digest))
}

/// The function checks `section` against `platforms`, `profile` and `role` and reports defects in this
/// order. The caller has found `profile`, `role` and `section` to be objects. The function checks
/// `platforms` and each member on access. The caller passes values that nest within
/// [`json::MAX_DEPTH`] levels, the JSON reader's limit: the function writes a value into a defect by
/// [`repr`] with one nested call for each level.
///
/// - If `platform.row` identifies no row in `platforms`, the function returns only the missing-row
///   defect.
/// - The [`platform_defect`] of the row, with a `host` that is no object read as an empty one.
/// - A falsy `episode` or `revision`; an `executable.sha256` other than 64 of `0-9a-f`; a `toolchain`
///   without nonempty strings `rustc` and `cargo`; `dependencies` other than a nonempty array of
///   strings; a `build_environment` other than an object of strings, an empty one passing; an
///   `attempts_allowed` other than the integer 1 or `retries` other than the integer 0.
/// - The names whose recorded values differ across the recorded cases that are objects, sorted: each
///   input's `json.dumps` text, and the sorted-key text of each object `mappings` under the name
///   `mappings`, in one map. One role runs its cases from one environment, so a name repeated across
///   cases carries one value.
/// - Each declared case's defects, each sentence opening with the case's `id` by `str()`, read against
///   the recorded case at its index, an empty object where the receipt holds fewer, in this order: a
///   `command` other than the recorded executable's `path` followed by [`case_arguments`], an absent
///   `path` reading as null and so equal to a null head of `command`; `inputs`
///   other than an object of strings; declared inputs the recorded `inputs` lack; the
///   [`declared_inputs_differ`] of the role's `env`; recorded inputs that neither the case nor the
///   role's `env` declares, sorted; where the case's `inputs` or the role's `env` holds a name of
///   [`PATH_INPUTS`], no [`mappings_identity`] or, where that identity holds, a `mappings_after`
///   that is absent or other than the recorded `mappings.sha256`, but for the one null stated
///   below, and then the [`function_gap`] of the row; where the case's `inputs` holds `CHANNEL[0]`, no
///   [`acknowledged_exchange`]; where the role's `after` is truthy, a falsy `ack`; a present `stop`;
///   a present `device_stop`, the lane's word that the stop of the case's device functions is
///   unproven, whatever its value;
///   the duration; a truthy `closed`; in a role that holds `kill`, a `killed` other than an object of
///   kind `killed` with an ordinal, with the declared case's `id` as its `case` and with no
///   member `ended`, or an `exit` other than -9, and in
///   another role an `exit` other
///   than 0, an `executed` other than the case's `expected`, or no [`passing_summary`], read in that
///   order; a present `descendants`; a present `containment` or `custody`; those present of
///   [`LANE_CLOSED`], the lane's words that it closed or stopped the case, in one sentence that
///   names them and whatever their values; `witness_counts` that is no
///   object, or a declared witness without a positive integer count in it; `missing_witnesses` other
///   than an empty array.
///
/// The missing and undeclared inputs iterate the case's `inputs`, by key, item or code point. The
/// tests for a name of [`PATH_INPUTS`] and for `CHANNEL[0]` are membership in `inputs` as it stands: a
/// key of an object, an equal item of an array, or a substring of a string. A name of [`PATH_INPUTS`]
/// is named as well where it is a key of the role's `env`: the lane gives a case the names of its
/// role's `env` beside its own and takes the case's mappings file from them, so a path input selects
/// that file whichever of the two declares it.
///
/// The lane reads a case's mappings file by its path ahead of the case, for `mappings`, and again
/// behind it, for `mappings_after`: the digest it then finds, or null where it reads no digest, be it
/// that no file stands there or that the read fails. Beside such a null, where a reading stands
/// ahead of the case, the lane says which in `mappings_unread`: `absent` where its reader found
/// no entry at the path, `refused` where the reader refused the file as too long or as changed
/// under the read, and `failed` for every other read that gave no facts. A role that follows
/// another waits for that
/// role's readiness between the first read and the case's start, and a release and a bind inside
/// that wait leave another file at the same path, on which the case then runs. So a
/// `mappings_after` other than the recorded `mappings.sha256` is the defect, and so is an absent
/// one: a receipt with no second read shows nothing of the file at the case's end. The recorded
/// digest beside a `mappings_unread`, of any value, is the defect as well: the lane writes that
/// member only where it read no digest, so such an entry contradicts itself. The rule refuses
/// that contradiction and no more: an entry whose member is taken out as its digest is set
/// passes it, and so does one whose word is changed to `absent` beside its null. The pass reads
/// the receipt's own values; the command `judge` then holds the member to the case's exit event
/// in the observer's log, where the lane wrote the same word, and refuses both.
///
/// One null is no defect. A case that names `KESTRIKE_RELEASE_STATE_DIR` and no `KESTRIKE_MAPPINGS`
/// is taken as one that releases the binding of that directory, and a release that succeeds has
/// unlinked the file. The null passes only under the lane's word that no entry stood at the path,
/// a `mappings_unread` that is the text `absent`, and with the case's own evidence of that
/// release, which the lane records from the case's `observe: ` lines: among the entry's
/// `observed`, exactly one event
/// named `mappings-selected` and one named `mappings-released` whose `case` is the case's `id`,
/// each with a `detail` equal to the recorded `mappings.sha256`. The case prints the first with the
/// digest of the record it selected its device from and the second with the digest of the record
/// its successful release consumed under the owner lock, so the two show that the case ran on, and
/// released, the record the lane read ahead of it. A null with an event missing, repeated, of
/// another case or of another digest is the defect. So is a null under `refused`, under `failed`,
/// under any other value or under no `mappings_unread`: the lane's reader refused the file or
/// could not read the path, or the receipt, as a lane that wrote no such member left it, does not
/// say why it holds no digest. The role's `credited` and `first_failure` decide none of this.
///
/// The pass reads the two events from the entry alone, by their `name`, `case` and `detail`. An
/// entry's `observed` is the receipt's own copy of what the lane appended to the observer's log,
/// so a receipt written or edited outside a run can hold two such objects with no release behind
/// them. [`released`] states the rule once. The lane's command `judge`, which reads the files
/// of a run, holds each case that is a release by its declaration, by [`releases`], to the
/// observer's log of the receipt's episode, whatever `mappings_after` its entry records: the
/// start event the case records, and one observation of each name for the case with the recorded
/// digest, the selection behind that start event and ahead of the release and both ahead of the
/// case's exit event; and to the case's own transcripts, which must print the line of each of
/// the two observations once with that digest, the selection's ahead of the release's where one
/// transcript prints both. It holds the entry's events of the two names to the log's as well:
/// among the entry's `observed`, `killed` and `ready`, which the order judge reads, one event of
/// each name, under `observed` and equal to the log's in every member. And it holds the start
/// event, the two observations and the exit event to the word of
/// the run that the lane writes into each of its events and into the receipt's directory.
///
/// The command `hardware-lane judge` alone holds a run to its files, so it is the one caller
/// whose credit of a release rests on a run. A caller of the pass with a decoded receipt alone,
/// as [`judge_launch`](super::judge_launch) and each importer of a receipt is, reads no log and
/// is held to the receipt's own members. For a release that is the entry's word twice over:
/// the two events under a null are the receipt's copies, and an entry whose `mappings_after`
/// is the recorded digest passes with no event of a release at all, which the command refuses
/// beside the run's files. Such a caller takes no release as shown by the pass.
///
/// The rule compares two reads by path and holds no more than they show. It finds a file that
/// differs at the lane's second read. A file replaced and put back between the two reads passes it,
/// and neither read is the case's own, so equal digests do not show which file a case that names
/// `KESTRIKE_MAPPINGS` read. A null shows that no entry stood at the path only under the lane's
/// word `absent`, which is the receipt's own word as the null is: a caller of the pass that reads
/// no file of a run takes it as the receipt gives it.
///
/// A case's duration limit is its `deadline` plus the poll of 0.05 plus [`OBSERVER_SECONDS`], plus its
/// `grace` in a role that holds `kill`, summed in that order as doubles. A recorded `seconds` that is a
/// boolean, no number, NaN, or outside 0 to the limit, ends included, is the defect; an integer
/// `seconds` meets the limit by its exact value.
///
/// The limit's terms past the deadline allow for the supervisor's poll and observer lock after a case
/// exits, and `grace` allows for a killed case's process group to end. For a role that holds `kill`,
/// the check reads the `killed` record and the exit in place of a summary, since a killed case prints
/// none. The lane writes the member `ended` into what it stores of a kill where it found the
/// leader ended ahead of its send: that leader did not end by the kill at the declared point,
/// and a `killed` that holds the member is the defect of a case that was not killed there. What
/// a lane that wrote no such member stored of a kill holds none, so the member's absence does
/// not show that the kill ended the leader. The lane's kill names the case it killed, so a
/// `killed` whose `case` is not the declared case's `id` is the kill of another case, and the
/// same defect; the pass reads that name from the entry's copy, and the lane's command `judge`
/// then holds the copy to the observer's log, within the case's run.
///
/// # Errors
///
/// The function returns a fault where Python raises at a read of the pass: `platforms` that cannot be
/// tested for the row's name, or an array or a string that holds it; a platform row that is no object;
/// a truthy `executable` that is no object; recorded `cases` that do not iterate, or a nonempty string
/// or object read at a declared case's index; a recorded case that is no object read at that index, or
/// whose truthy `inputs` is no object; the role's `cases` absent, not iterable or holding a value that
/// is no object; a declared case without `id`, or with `inputs` absent, not iterable or holding an
/// array or an object; a `deadline`, or in a role that holds `kill` a `grace`, that is absent, neither
/// a number nor a boolean, or an integer past a double's range; in a role that holds no `kill`, an
/// absent `expected` behind an `exit` equal to 0;
/// an absent or unreadable `witnesses` beside an object of counts;
/// and each fault of a rule the pass calls, [`passing_summary`] among them.
pub fn recorded_defects(
    platforms: &Value,
    profile: &Object,
    role: &Object,
    section: &Object,
) -> Result<Vec<Text>, Text> {
    let named = recorded_row(section);
    let Some((name, row)) = platform_row(platforms, named)? else {
        let defect = match named {
            None => Text::from("the receipt names no platform row"),
            Some(name) => text!(
                "the receipt names no platform row of the manifest: ",
                name.repr()
            ),
        };
        return Ok(vec![defect]);
    };
    let empty = Object::new();
    let host = match section.get("host") {
        Some(Value::Object(host)) => host,
        _ => &empty,
    };
    let mut defects: Vec<Text> = platform_defect(name, row, profile, host)?
        .into_iter()
        .collect();
    let mut say = |sentence: &str| defects.push(Text::from(sentence));
    if !truthy(keyed(Some(section), "episode")) || !truthy(keyed(Some(section), "revision")) {
        say("the receipt names no episode or revision");
    }
    let executable = object_or_empty(section.get("executable"), "the receipt's `executable`")?;
    if !digest(keyed(executable, "sha256")) {
        say("the receipt names no executable digest");
    }
    let toolchain = matches!(section.get("toolchain"), Some(Value::Object(toolchain))
        if ["rustc", "cargo"].iter().all(|tool| matches!(toolchain.get(tool),
            Some(Value::String(version)) if !version.is_empty())));
    if !toolchain {
        say("the receipt names no toolchain");
    }
    let dependencies = matches!(section.get("dependencies"), Some(Value::Array(dependencies))
        if !dependencies.is_empty()
            && dependencies.iter().all(|entry| matches!(entry, Value::String(_))));
    if !dependencies {
        say("the receipt names no resolved dependencies");
    }
    let environment = matches!(section.get("build_environment"), Some(Value::Object(environment))
        if environment.iter().all(|(_, value)| matches!(value, Value::String(_))));
    if !environment {
        say("the receipt records no build environment");
    }
    let exactly = |key: &str, count: u64| {
        let value = keyed(Some(section), key);
        ordinal(value) && equal(value, &Value::Integer(Integer::from(count)))
    };
    if !(exactly("attempts_allowed", 1) && exactly("retries", 0)) {
        say("the receipt allows a retry: every case runs exactly once");
    }
    let entries = section.get("cases").unwrap_or(&NO_CASES);
    let varying = varying_names(entries)?;
    if !varying.is_empty() {
        defects.push(text!(
            "the role's cases record different values for ",
            repr(&Value::Array(varying))
        ));
    }
    let cases = member(role, "the role", "cases")?;
    let declared = shape::items(cases).map_err(|fault| shaped("the role's `cases`", &fault))?;
    let recorded =
        shape::count(entries).map_err(|fault| shaped("the receipt's `cases`", &fault))?;
    let context = Context {
        name,
        row,
        role,
        path: keyed(executable, "path"),
    };
    for (index, case) in declared.enumerate() {
        let entry = if index < recorded {
            recorded_entry(entries, index)?
        } else {
            &empty
        };
        let case = case
            .object()
            .map_err(|fault| shaped("a declared case", &fault))?;
        context.case_defects(case, entry, &mut defects)?;
    }
    Ok(defects)
}

fn platform_row<'a>(
    platforms: &'a Value,
    named: Option<&'a Text>,
) -> Result<Option<(&'a Text, &'a Object)>, Text> {
    let at = "the manifest's `platforms`";
    let held = match (platforms, named) {
        (Value::Object(rows), Some(name)) => {
            return match rows.get_text(name) {
                Some(row) => shape::object(row)
                    .map(|row| Some((name, row)))
                    .map_err(|fault| shaped("the manifest's platform row", &fault)),
                None => Ok(None),
            };
        }
        (Value::Object(_), None) => false,
        (Value::Array(rows), named) => rows.iter().any(|row| match (row, named) {
            (Value::Null, None) => true,
            (Value::String(row), Some(name)) => row == name,
            _ => false,
        }),
        (Value::String(rows), Some(name)) => rows.contains(name),
        (Value::String(_), None) => {
            return Err(shaped(
                "the row name of the receipt's `platform`",
                &Fault::Text("null"),
            ));
        }
        (other, _) => return Err(shaped(at, &Fault::Iterated(shape::kind(other)))),
    };
    if held {
        Err(shaped(at, &Fault::Keyed(shape::kind(platforms))))
    } else {
        Ok(None)
    }
}

/// An input named `mappings` and an object `mappings` add their texts to one set of `values`.
fn varying_names(entries: &Value) -> Result<Vec<Value>, Text> {
    let items = shape::items(entries).map_err(|fault| shaped("the receipt's `cases`", &fault))?;
    let mut values: BTreeMap<Text, BTreeSet<String>> = BTreeMap::new();
    for item in items {
        let Item::Entry(Value::Object(entry)) = item else {
            continue;
        };
        let inputs = object_or_empty(entry.get("inputs"), "a recorded case's `inputs`")?;
        for (name, value) in inputs.into_iter().flat_map(Object::iter) {
            values
                .entry(name.clone())
                .or_default()
                .insert(json::line(value));
        }
        if let Some(mappings @ Value::Object(_)) = entry.get("mappings") {
            values
                .entry(Text::from("mappings"))
                .or_default()
                .insert(json::line_sorted(mappings));
        }
    }
    Ok(values
        .into_iter()
        .filter(|(_, seen)| seen.len() > 1)
        .map(|(name, _)| Value::String(name))
        .collect())
}

fn recorded_entry(entries: &Value, index: usize) -> Result<&Object, Text> {
    match entries {
        Value::Array(items) => {
            shape::object(&items[index]).map_err(|fault| shaped("a recorded case", &fault))
        }
        Value::Object(_) => Err(text!("the receipt's `cases` holds no `", index, "`")),
        other => Err(shaped("a recorded case", &Fault::Keyed(shape::kind(other)))),
    }
}

fn digest(value: &Value) -> bool {
    matches!(value, Value::String(digest) if digest.as_bytes().len() == 64
        && digest.as_bytes().iter().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
}

/// `number` is the double Python adds for `value`: a float itself, a boolean as 0 or 1, and an integer
/// as the double its decimal digits parse to, or [`Fault::Overflow`] where that double is infinite.
fn number(value: &Value, at: &str) -> Result<f64, Text> {
    match value {
        Value::Float(float) => Ok(*float),
        Value::Bool(flag) => Ok(f64::from(u8::from(*flag))),
        Value::Integer(integer) => integer
            .to_string()
            .parse::<f64>()
            .ok()
            .filter(|float| float.is_finite())
            .ok_or_else(|| shaped(at, &Fault::Overflow)),
        other => Err(text!(
            at,
            ": ",
            shape::kind(other),
            " stands where a number is added"
        )),
    }
}

fn at_most(left: &Value, right: &Value) -> bool {
    less(left, right) == Some(true) || equal(left, right)
}

fn iterate<'a>(value: &'a Value, at: &str) -> Result<Cow<'a, [Value]>, Text> {
    iterated(value).ok_or_else(|| shaped(at, &Fault::Iterated(shape::kind(value))))
}

/// `hashed` faults where Python's `hash(value)` raises, for an array or an object.
fn hashed(value: &Value, at: &str) -> Result<(), Text> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(shaped(at, &Fault::Hashed(shape::kind(value)))),
        _ => Ok(()),
    }
}

struct Context<'a> {
    name: &'a Text,
    row: &'a Object,
    role: &'a Object,
    /// The recorded executable's `path`, null where the receipt names none.
    path: &'a Value,
}

impl Context<'_> {
    fn case_defects(
        &self,
        case: &Object,
        entry: &Object,
        defects: &mut Vec<Text>,
    ) -> Result<(), Text> {
        // `case_arguments` also requires `id`, so reading `id` here preserves the missing-field
        // failure.
        let declared_id = member(case, "the declared case", "id")?;
        let id = str_of(declared_id);
        let mut say = |sentence: Text| defects.push(text!(id, " ", sentence));
        let read = |key: &str| keyed(Some(entry), key);
        let command = read("command");
        let arguments = case_arguments(case)?;
        let exact = match command {
            Value::Array(items) => {
                items.len() == 1 + arguments.len()
                    && equal(&items[0], self.path)
                    && items[1..]
                        .iter()
                        .zip(&arguments)
                        .all(|(item, argument)| same(item, argument))
            }
            _ => false,
        };
        if !exact {
            say(text!(
                "records a command other than the exact-ID run of the recorded executable: ",
                repr(command)
            ));
        }
        let inputs = read("inputs");
        if !matches!(inputs, Value::Object(inputs)
            if inputs.iter().all(|(_, value)| matches!(value, Value::String(_))))
        {
            say(text!(
                "records inputs that are not an environment of strings: ",
                repr(inputs)
            ));
        }
        let none = Value::Object(Object::new());
        let given = if truthy(inputs) { inputs } else { &none };
        let given_names =
            shape::object(given).map_err(|fault| shaped("the recorded case's `inputs`", &fault))?;
        let names = member(case, "the declared case", "inputs")?;
        let at = DECLARED_INPUTS;
        let declared = iterate(names, at)?;
        let mut missing = Vec::new();
        for name in declared.iter() {
            hashed(name, at)?;
            if !matches!(name, Value::String(name) if given_names.get_text(name).is_some()) {
                missing.push(name.clone());
            }
        }
        if !missing.is_empty() {
            say(text!("lacks inputs ", repr(&Value::Array(missing))));
        }
        let differing = declared_inputs_differ(self.role, given)?;
        if !differing.is_empty() {
            say(text!(
                "inputs ",
                repr(&Value::Object(differing)),
                " differ from the role's declared ",
                str_of(member(self.role, "the role", "env")?)
            ));
        }
        let keys = |object: &Object| -> Vec<Value> {
            object
                .iter()
                .map(|(key, _)| Value::String(key.clone()))
                .collect()
        };
        let mut taken = declared.into_owned();
        if let Some(Value::Object(env)) = self.role.get("env") {
            taken.extend(keys(env));
        }
        let recorded = keys(given_names);
        let undeclared = sorted(
            difference(&recorded, &taken),
            "the recorded case's `inputs`",
        )?;
        if !undeclared.is_empty() {
            say(text!(
                "ran with inputs ",
                listed(&undeclared),
                " the manifest does not declare for it"
            ));
        }
        let [mappings, state_directory] = PATH_INPUTS;
        let names_mappings = selects(self.role, names, mappings)?;
        let names_path = names_mappings || selects(self.role, names, state_directory)?;
        let identified = names_path && mappings_identity(entry)?;
        if names_path && !identified {
            say(text!(
                "records no mappings identity for the mappings file its inputs name"
            ));
        }
        if identified {
            let before = keyed(shape::object(read("mappings")).ok(), "sha256");
            // The lane writes its word of an unread path only where it read no digest, so the
            // recorded digest passes only with no such member beside it.
            let ended = match equal(read("mappings_after"), before) {
                true => entry.get(MAPPINGS_UNREAD).is_some(),
                false => released(self.role, case, entry)?.is_none(),
            };
            if ended {
                say(text!(ENDED));
            }
        }
        if names_path && let Some(gap) = function_gap(self.name, self.row, entry)? {
            say(gap);
        }
        if holds(names, CHANNEL[0])? && !acknowledged_exchange(entry)? {
            say(text!(
                "records no single acknowledged containment exchange naming its endpoint with a census"
            ));
        }
        let after = keyed(Some(self.role), "after");
        if truthy(after) && !truthy(read("ack")) {
            say(text!(
                "started without the ",
                str_of(after),
                " role's readiness"
            ));
        }
        if let Some(stop) = entry.get("stop") {
            say(text!(
                "stopped by ",
                str_of(stop),
                "; its output is cut off"
            ));
        }
        if entry.get("device_stop").is_some() {
            say(text!("records an unproven stop of its device functions"));
        }
        let seconds = read("seconds");
        let deadline = member(case, "the declared case", "deadline")?;
        let killed_role = self.role.get("kill").is_some();
        let mut limit =
            number(deadline, "the declared case's `deadline`")? + POLL + OBSERVER_SECONDS;
        limit += if killed_role {
            let grace = member(case, "the declared case", "grace")?;
            number(grace, "the declared case's `grace`")?
        } else {
            0.0
        };
        let zero = Value::Integer(Integer::from(0_u64));
        let within = matches!(seconds, Value::Integer(_) | Value::Float(_))
            && at_most(&zero, seconds)
            && at_most(seconds, &Value::Float(limit));
        if !within {
            say(text!(
                "records no duration within its ",
                str_of(deadline),
                " s deadline: ",
                repr(seconds)
            ));
        }
        if truthy(read("closed")) {
            say(text!("closed on a SIGTERM; its run was cut short"));
        }
        let exit = read("exit");
        if killed_role {
            let sigkill = Integer::from_digits(true, "9").expect("`9` is a decimal integer");
            let killed = matches!(read("killed"), Value::Object(killed)
                if matches!(killed.get("kind"), Some(Value::String(kind)) if *kind == "killed")
                    && ordinal(keyed(Some(killed), "ordinal"))
                    && equal(keyed(Some(killed), "case"), declared_id)
                    && killed.get("ended").is_none());
            if !(killed && equal(exit, &Value::Integer(sigkill))) {
                say(text!(
                    "was not killed at its declared point; exit ",
                    str_of(exit)
                ));
            }
        } else if !equal(exit, &zero)
            || !equal(
                read("executed"),
                member(case, "the declared case", "expected")?,
            )
            || !passing_summary(entry, case)?
        {
            say(text!(
                "exited ",
                str_of(exit),
                " with ",
                str_of(read("summary"))
            ));
        }
        if entry.get("descendants").is_some() {
            say(text!("left descendants running"));
        }
        if entry.get("containment").is_some() || entry.get("custody").is_some() {
            say(text!("asked for containment or holds custody"));
        }
        let closed: Vec<&str> = LANE_CLOSED
            .into_iter()
            .filter(|&member| entry.get(member).is_some())
            .collect();
        if !closed.is_empty() {
            say(text!(
                "records that the lane closed or stopped it: ",
                closed.join(", ")
            ));
        }
        if let Value::Object(counts) = read("witness_counts") {
            let at = "the declared case's `witnesses`";
            let witnesses = member(case, "the declared case", "witnesses")?;
            let mut lacking = Vec::new();
            for witness in iterate(witnesses, at)?.iter() {
                hashed(witness, at)?;
                let count = match witness {
                    Value::String(name) => counts.get_text(name),
                    _ => None,
                };
                if !count.is_some_and(|count| ordinal(count) && less(&zero, count) == Some(true)) {
                    lacking.push(witness.clone());
                }
            }
            if !lacking.is_empty() {
                say(text!("lacks witnesses ", repr(&Value::Array(lacking))));
            }
        } else {
            say(text!("records no witness_counts"));
        }
        let missing = read("missing_witnesses");
        if !matches!(missing, Value::Array(items) if items.is_empty()) {
            say(text!("lacks witnesses ", str_of(missing)));
        }
        Ok(())
    }
}

/// `passing_summary` returns `Ok(true)` when `entry` holds a `summary` array containing exactly one
/// string that [`selector::parse_summaries`] reads as one target of one summary line, 0 failed and
/// `passed` equal to the declared case's `expected`. A parse that returns
/// [`selector::Error::Refused`] yields `Ok(false)`. The members `summary` and `expected` may be absent
/// or of any kind.
///
/// # Errors
///
/// The function returns `Err` for a singleton `summary` array containing a non-string, for the text of
/// a parse that returns [`selector::Error::Fault`], or for a `case` without `expected` where the parse
/// gives one target of one line and 0 failed.
pub fn passing_summary(entry: &Object, case: &Object) -> Result<bool, Text> {
    let Some(Value::Array(summary)) = entry.get("summary") else {
        return Ok(false);
    };
    let [item] = summary.as_slice() else {
        return Ok(false);
    };
    let run = string(item, "the recorded `summary` item")?;
    let parsed = match selector::parse_summaries(run) {
        Ok(parsed) => parsed,
        Err(selector::Error::Refused(_)) => return Ok(false),
        Err(selector::Error::Fault(fault)) => return Err(fault),
    };
    let [(_, target)] = parsed.as_slice() else {
        return Ok(false);
    };
    Ok(target.lines() == 1
        && *target.failed() == Integer::from(0_u64)
        && equal(
            &Value::Integer(target.passed().clone()),
            member(case, "the declared case", "expected")?,
        ))
}

#[cfg(test)]
#[path = "defects_tests.rs"]
mod tests;
