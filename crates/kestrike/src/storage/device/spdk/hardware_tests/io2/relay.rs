//! What the case relays of its two judge runs, and what it adds to `RECORD`. The judge names no target with the suffix `-capture`, so each judge run of a run with a targets file reads a copy of that file: the arm "none"'s holds that arm's rows as they stand, and the capture arm's holds its rows with the suffix taken off. A row of the file's kind that neither arm measures stands in no copy, one whose name behind the kind is of the alphabet of a measure's name and misspelt among them: the split takes it as another case's row. A row that is no row of that kind, or whose name behind the kind is empty or holds a byte outside that alphabet, refuses the file for both arms, as the judge refuses it, and so does a row that holds the retired member `target` or repeats the `id` of an earlier row. Of the capture samples' lines the case relays three, each under its target's name with the suffix added, and drops the rest: a figure that the capture tenure did not measure is no line of the run.

use serde_json::{Value, json};

use super::super::cell::json;
use super::super::cell::record::{Ended, membered};
use super::pass::GAP_S;
use super::tenure::{Captured, Counted, SHARE_PERCENT};

pub(crate) const SUFFIX: &str = "-capture";

/// The measures of the capture arm, by the judge's names.
pub(crate) const CAPTURED: [&str; 3] = ["hit-latency-p50", "hit-latency-p99", "hit-throughput"];

/// The measures of the arm "none", by the judge's names: a hit and a fill with no pass in flight.
pub(crate) const NONE: [&str; 5] = [
    "hit-latency-p50",
    "hit-latency-p99",
    "hit-throughput",
    "fill-latency-p99",
    "fill-throughput",
];

pub(crate) const TEXT_LIMIT: usize = 256;

/// The refusal of a targets file with a row that holds the retired member `target`; the row's place in the file follows it.
pub(crate) const RETIRED: &str = "the targets file: a row holds the retired member target";

/// The refusal of a targets file with a row whose `id` repeats the `id` of an earlier row; the later row's place in the file follows it.
pub(crate) const REPEATED: &str = "the targets file: a row repeats the id of an earlier row";

/// The targets files of the two judge runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Copies {
    pub(crate) none: Vec<u8>,
    pub(crate) capture: Vec<u8>,
}

/// `copies` gives each judge run the rows of a targets file that its arm measures, by their `id`: a row of a measure in [`NONE`] goes to the arm "none"'s copy as it stands, and a row of a measure in [`CAPTURED`] with `-capture` behind it goes to the capture arm's copy under the id without the suffix, its other members as they stand. Every other row of the file's kind is another case's and stands in neither copy, whatever its id ends in. A row whose id does not open with the file's kind and a dot, or whose name behind the dot is empty or holds a byte outside the cell's alphabet of a measure's name (lower-case ASCII letters, digits and hyphens), names no measure and is no row of that kind: it refuses the file for both arms, as the judge refuses a file with such a row. A name of that alphabet that neither arm lists, a misspelt one among them, is taken as another case's row. Both copies hold the two root keys `kind` and `targets` alone, so a file whose root holds another key is refused here, as the judge refuses it.
///
/// The judge refuses a whole file for two more faults of a row, and the split holds every row to both ahead of its routing, the rows that stand in neither copy among them: a row that holds the retired member `target`, with or without an `id`, and a row whose `id` repeats the `id` of an earlier row. Either refuses the file for both arms, by its own words with the row's place in the file. A split that left such a row out would turn a file the judge refuses whole into two copies its runs take. The ids are compared whole, so a row and its twin under `-capture` both stand.
///
/// The file is read by the cell's reader, once for each copy, whose grammar is the judge's: a file with a key twice in one object, at the root or in any row, or with an integer past 64 bits, is refused here as the judge refuses it, and a row of a file that reader takes is refused for no number in it and for no key beside its `id` and the retired `target`. Each copy is written from the reader's tree by [`written`]: a row's members stand in the file's order, and an integer and a decimal stand as the file spelled them, in a row of either arm, so no figure of a row passes through a binary float.
pub(crate) fn copies(targets: &[u8]) -> Result<Copies, String> {
    Ok(Copies {
        none: copy_of(targets, Copied::None)?,
        capture: copy_of(targets, Copied::Capture)?,
    })
}

/// The arm whose rows a targets copy holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Copied {
    None,
    Capture,
}

/// One arm's copy of a targets file, by the rule of [`copies`], which is this for each arm. The whole file is read and held to the same grammar for either arm, and every row to the judge's two refusals over a whole file ([`RETIRED`], [`REPEATED`]), so a file is refused for both or for neither; of the rows, only the arm's own are taken up and written. A run makes the arm "none"'s copy ahead of that arm's judge run and the capture arm's behind its verdict, so no row of the capture arm is written inside the arm "none"'s window.
pub(crate) fn copy_of(targets: &[u8], arm: Copied) -> Result<Vec<u8>, String> {
    use json::Value as Read;
    let unread =
        || "the targets file: no object of a kind and of rows that each hold an id".to_owned();
    let Ok(Read::Object(root)) = json::parse(targets) else {
        return Err(unread());
    };
    let member = |key: &str| root.iter().find(|(name, _)| name == key);
    let (Some((_, Read::Text(kind))), Some((_, Read::Array(rows))), 2) =
        (member("kind"), member("targets"), root.len())
    else {
        return Err(unread());
    };
    let mut own = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (at, row) in rows.iter().enumerate() {
        let Read::Object(members) = row else {
            return Err(unread());
        };
        if members.iter().any(|(name, _)| name == "target") {
            return Err(format!("{RETIRED}: targets[{at}]"));
        }
        let id = members.iter().find_map(|(name, value)| match value {
            Read::Text(id) if name == "id" => Some(id),
            _ => None,
        });
        // The alphabet of a measure's name, as the cell reads it off a judge's line.
        let word = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        let Some(name) = id
            .and_then(|id| id.strip_prefix(kind.as_str()))
            .and_then(|name| name.strip_prefix('.'))
            .filter(|name| !name.is_empty() && name.bytes().all(word))
        else {
            return Err(unread());
        };
        // The whole id, so a row and its twin under the suffix are two rows.
        if !id.is_some_and(|id| seen.insert(id.as_str())) {
            return Err(format!("{REPEATED}: targets[{at}]"));
        }
        match (arm, name.strip_suffix(SUFFIX)) {
            (Copied::Capture, Some(twin)) if CAPTURED.contains(&twin) => {
                let twin = Read::Text(format!("{kind}.{twin}"));
                let renamed = members.iter().map(|(name, value)| match name == "id" {
                    true => (name.clone(), twin.clone()),
                    false => (name.clone(), value.clone()),
                });
                own.push(Read::Object(renamed.collect()));
            }
            (Copied::None, None) if NONE.contains(&name) => own.push(row.clone()),
            _ => {}
        }
    }
    let root = vec![
        ("kind".to_owned(), Read::Text(kind.clone())),
        ("targets".to_owned(), Read::Array(own)),
    ];
    let mut text = String::new();
    written(&Read::Object(root), &mut text);
    Ok(text.into_bytes())
}

/// The target ids each arm of a run owes a line of, which `RECORD` states under `arms` as each arm's `owed`. A run that was given no targets file owes the ids of [`Owed::plain`]. A run with a targets file owes, for each arm, the ids of the rows that the arm's copy of the file holds ([`owed_of`]), and an arm whose copy the run did not seal has `None`: its judge was asked for no row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Owed {
    pub(crate) none: Option<Vec<String>>,
    pub(crate) capture: Option<Vec<String>>,
}

impl Owed {
    /// The ids both arms owe in a run of `kind` that was given no targets file: for the arm "none" the kind's word, a dot and each name of [`NONE`], and for the capture arm each name of [`CAPTURED`] so, with [`SUFFIX`] behind it.
    pub(crate) fn plain(kind: &str) -> Self {
        let ids = |names: &[&str], suffix: &str| -> Vec<String> {
            let id = |name: &&str| format!("{kind}.{name}{suffix}");
            names.iter().map(id).collect()
        };
        Self {
            none: Some(ids(&NONE, "")),
            capture: Some(ids(&CAPTURED, SUFFIX)),
        }
    }
}

/// The ids of the rows in `copy`, the copy of a targets file that [`copy_of`] wrote for `arm`, in the copy's order and as the targets file spells them: the arm "none"'s rows stand in its copy as the file holds them, and the capture arm's stand there with [`SUFFIX`] taken off, which is put back here. They are the ids under which the arm's lines are relayed, so an arm that relayed a line of each has a line of every row it owes. `None` for bytes that are no object with a list of rows that each state an id as a text, which no copy of [`copy_of`] is.
pub(crate) fn owed_of(copy: &[u8], arm: Copied) -> Option<Vec<String>> {
    use json::Value as Read;
    let Ok(Read::Object(root)) = json::parse(copy) else {
        return None;
    };
    let rows = root.into_iter().find_map(|(name, value)| match value {
        Read::Array(rows) if name == "targets" => Some(rows),
        _ => None,
    })?;
    let suffix = match arm {
        Copied::None => "",
        Copied::Capture => SUFFIX,
    };
    let id = |row: Read| {
        let Read::Object(members) = row else {
            return None;
        };
        members.into_iter().find_map(|(name, value)| match value {
            Read::Text(id) if name == "id" => Some(format!("{id}{suffix}")),
            _ => None,
        })
    };
    rows.into_iter().map(id).collect()
}

/// Writes `value`, a tree of the cell's reader, behind `text` as JSON with no space between its tokens: an integer in its decimal digits and a decimal by the token the reader kept, each as its file spelled it, a text and a key with the escapes a JSON string needs, and an object's members in the tree's order. The reader bounds the tree's depth, which bounds this function's.
fn written(value: &json::Value, text: &mut String) {
    use json::Value as Read;
    let quoted = |text: &str| Value::from(text).to_string();
    match value {
        Read::Null => text.push_str("null"),
        Read::Bool(set) => text.push_str(if *set { "true" } else { "false" }),
        Read::Integer(integer) => text.push_str(&integer.to_string()),
        Read::Decimal(token) => text.push_str(token),
        Read::Text(characters) => text.push_str(&quoted(characters)),
        Read::Array(items) => {
            text.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    text.push(',');
                }
                written(item, text);
            }
            text.push(']');
        }
        Read::Object(members) => {
            text.push('{');
            for (at, (key, member)) in members.iter().enumerate() {
                if at > 0 {
                    text.push(',');
                }
                text.push_str(&quoted(key));
                text.push(':');
                written(member, text);
            }
            text.push('}');
        }
    }
}

/// `renamed` keeps the judge's lines of the measures in `names`, in the judge's order, each with `suffix` behind its target's name. The capture arm's names are [`CAPTURED`] and its suffix is [`SUFFIX`].
pub(crate) fn renamed(
    lines: &[String],
    kind: &str,
    (names, suffix): (&[&str], &str),
) -> Vec<String> {
    let renamed = |line: &String| {
        names.iter().find_map(|name| {
            let head = format!("MEASURE {{\"target\": \"{kind}.{name}\", ");
            let rest = line.strip_prefix(&head)?;
            Some(format!(
                "MEASURE {{\"target\": \"{kind}.{name}{suffix}\", {rest}"
            ))
        })
    };
    lines.iter().filter_map(renamed).collect()
}

/// The longest prefix of `text` whose JSON string body holds at most [`TEXT_LIMIT`] bytes, the bound the cell clips its own record's texts to.
pub(crate) fn clipped(text: &str) -> &str {
    let mut left = TEXT_LIMIT;
    for (at, one) in text.char_indices() {
        let width = json!(one.to_string()).to_string().len() - 2;
        match left.checked_sub(width) {
            Some(rest) => left = rest,
            None => return &text[..at],
        }
    }
    text
}

/// The serving thread's processor time between two readings, with the interval of the run's clock between the same two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Windowed {
    /// The microseconds of the thread's processor clock between the two readings.
    pub(crate) cpu_us: u64,
    /// The microseconds of the run's clock between the same two readings.
    pub(crate) window_us: u64,
}

/// The arm "none"'s saturation span for `RECORD`: the count of the rows it sampled, its microseconds, and the serving thread's processor microseconds with the interval of the run's clock they were read over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Saturated {
    /// The count of the span's rows in the five phases' samples, between the span's opening line and its closing one. `completed` holds each get that missed and the fill it queued; `hits` is the gets answered with a hit.
    pub(crate) rows: Counted,
    /// The span's microseconds, from its opening reading to its closing one in the five phases' samples.
    pub(crate) length_us: u64,
    /// The processor time between the first and the last reading inside the span at which the thread's processor clock was read, and the interval of the run's clock between those two readings; `None` where fewer than two such readings lie inside the span. `RECORD` states the two as `cpu_us` and `cpu_window_us`, both null together. The processor clock is read only where the five phases read their own clock, so the interval can lie short of `length_us` by more than the grain at either end: a reader pairs `cpu_us` with `cpu_window_us` and never with `length_us`.
    pub(crate) cpu: Option<Windowed>,
    /// The least spacing, on the run's clock, between two readings of the processor clock that were kept: the grain the reading was taken at. It bounds neither end of the interval above.
    pub(crate) cpu_grain_us: u64,
}

/// The four counts of `rows` as the members `completed`, `hits`, `refused` and `failed` of `stated`, an object of `RECORD`.
fn counted(mut stated: Value, rows: Counted) -> Value {
    stated["completed"] = rows.completed.into();
    stated["hits"] = rows.hits.into();
    stated["refused"] = rows.refused.into();
    stated["failed"] = rows.failed.into();
    stated
}

impl Saturated {
    fn json(&self) -> Value {
        let stated = json!({
            "length_us": self.length_us,
            "cpu_us": self.cpu.map(|cpu| cpu.cpu_us),
            "cpu_window_us": self.cpu.map(|cpu| cpu.window_us),
            "cpu_grain_us": self.cpu_grain_us,
        });
        counted(stated, self.rows)
    }
}

/// One closed span of the arm "none" for `RECORD`'s `spans`: the phase, the span's microseconds from its opening reading to its closing one in the five phases' samples, and the count of the rows it sampled between its opening line and its closing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Phased {
    pub(crate) phase: &'static str,
    pub(crate) length_us: u64,
    pub(crate) rows: Counted,
}

impl Phased {
    /// The span's object: `phase`, `length_us`, the four counts as `saturation` states them, and `fills_refused` and `fills_failed`, the span's fills that the cache refused and that ended in an error.
    fn json(&self) -> Value {
        let stated = json!({
            "phase": self.phase,
            "length_us": self.length_us,
            "fills_refused": self.rows.fills_refused,
            "fills_failed": self.rows.fills_failed,
        });
        counted(stated, self.rows)
    }
}

/// The capture arm's member of `RECORD`: the digest of its samples file, its open, each span's length with the microseconds the pass stood in flight and released, the rows the span sampled as `completed` with the gets among them answered with a hit, refused and failed as `hits`, `refused` and `failed`, and `cpu_us`, the serving thread's processor microseconds between the two reads that bracket the span's timed loop (the doc of the span's `cpu_us` names them), the pass's units and pace and the microseconds of the poll that encoded its cut, the working values, and what kept its lines back: the tenure's or the pass's cut, or the judge's refusal. `rate` is the workload's open-loop rate.
///
/// `cut_span` states the capture span that did not close ([`CutSpan`](super::tenure::CutSpan)): its phase, the four counts of the rows it sampled up to there, and `hits_from_draining`, the count of its hits that reported from the draining state, read behind the span's timed loop whatever ended it. It is null where each capture span that opened also closed.
///
/// `pass.ended` records the pass's clipped early-end cause independently of `cut`. Proof completion or an owner cut alone leaves `pass.ended` null.
pub(crate) fn record(
    captured: &Captured,
    samples_sha256: Option<&str>,
    judged: Option<&Result<Vec<String>, String>>,
    rate: u64,
) -> Value {
    let spans: Vec<Value> = (captured.spans.iter())
        .map(|span| {
            let stated = json!({
                "phase": span.phase,
                "length_us": span.length_us,
                "in_flight_us": span.flight.in_flight_us,
                "released_us": span.flight.released_us,
                "cpu_us": span.cpu_us,
            });
            counted(stated, span.rows)
        })
        .collect();
    let cut_span = captured.cut_span.map(|span| {
        let stated = json!({
            "phase": span.phase,
            "hits_from_draining": span.drained_hits,
        });
        counted(stated, span.rows)
    });
    json!({
        "samples_sha256": samples_sha256,
        "open": captured.open.as_ref().map(|open| open.json()),
        "spans": spans,
        "cut_span": cut_span,
        "pass": {
            "units": captured.units,
            "pace_us": captured.pace_us,
            "encode_us": captured.encode_us,
            "intact": captured.intact,
            "ended": captured.ended.as_ref().map(|ended| clipped(&ended.what)),
        },
        "working": {
            "in_flight_share_percent": SHARE_PERCENT,
            "pace_gap_s": GAP_S,
            "requests_per_second": rate,
        },
        "cut": captured.cut.as_ref().map(|cut| clipped(&cut.what)),
        "judge": judged.and_then(|judged| judged.as_ref().err()).map(|why| clipped(why)),
    })
}

/// Why the arm "none" printed no line, as one word from the cell's own members of the run's record, in the order the cell's end takes them; `None` where its lines were printed. `lines` is a judge that printed none, and `exit` an end that states no member.
pub(crate) fn none_withheld(ended: &Ended) -> Option<&'static str> {
    if ended.exit == 0 && !ended.measures.is_empty() {
        return None;
    }
    let words = ["cut", "release", "teardown", "unstopped", "limit", "judge"];
    let stated = words
        .into_iter()
        .find(|word| !ended.record[*word].is_null());
    Some(stated.unwrap_or(if ended.exit == 0 { "lines" } else { "exit" }))
}

/// Why the capture arm printed no line, as one word; `None` where its lines were printed. `judged`, where it holds lines, holds the capture judge's lines as [`amended`] takes them, kept and renamed for the capture arm, so a judge whose output held none of the arm's measures reads here as one that printed none. `unrun` is a run with no capture tenure, `cut` a tenure or a pass that ended early, `pass` a pass that did not end intact, `samples` a samples file with a phase open or not published, `share` the 95 percent rule, which a span of no length does not meet, `judge` a refusal of the capture samples' judge, `lines` a judge that printed none of the arm's measures, and `run` a run whose arm "none" has no verdict, or one that ended with exit 0 whose capture arm stands and was handed no result of its judge.
pub(crate) fn capture_withheld(
    capture: Option<(&Captured, Option<&str>)>,
    judged: Option<&Result<Vec<String>, String>>,
    exit: i32,
) -> Option<&'static str> {
    let Some((captured, digest)) = capture else {
        return Some("unrun");
    };
    Some(match judged {
        _ if captured.cut.is_some() => "cut",
        _ if !captured.intact => "pass",
        _ if !captured.samples.whole() || digest.is_none() => "samples",
        _ if !captured.stands() => "share",
        Some(Err(_)) => "judge",
        Some(Ok(lines)) if lines.is_empty() => "lines",
        Some(Ok(_)) if exit == 0 => return None,
        _ => "run",
    })
}

/// The figure of the judge's line for `measure` among `lines`, for the member `member` of `RECORD`: null where the judge printed no such line or the line holds no figure. Of the line with the head `MEASURE {"target": "<kind>.<measure>", ` the cell's reader, which keeps a decimal by its token, reads the one token behind `"value": ` directly after that head: a text to its closing quote, an object or a list to its closing bracket, any other token to the next `,` or `}`. The lines are read in their order: a line of that head with no `"value": ` directly behind the head ends the read with null, and a line whose token the reader refuses is passed over, so the next line of the same head is read in its place and the figure is null where no such line gives a token the reader takes. The figure is stated as the number it is only where that number restates the token and lies at or below [`MOST_S`], the bound the record's checker holds the figure to: an integer of the reader, or a plain decimal (digits with one point, no sign and no exponent) of at most six places behind the point, its trailing zeros dropped, that the shortest decimal of its parsed double equals once those zeros, and a point left bare, are dropped, and whose double lies below [`TIED_FROM`]; every other figure is refused by the member's name, so the record states no figure that a float rounded.
pub(super) fn line_value(
    lines: &[String],
    kind: &str,
    (measure, member): (&str, &str),
) -> Result<Value, String> {
    use json::Value as Read;
    let target = format!("{kind}.{measure}");
    let figure = |line: &String| {
        let rest = line.strip_prefix("MEASURE {\"target\": \"")?;
        let rest = rest.strip_prefix(target.as_str())?.strip_prefix("\", ")?;
        let Some(rest) = rest.strip_prefix("\"value\": ") else {
            return Some(None);
        };
        let (mut depth, mut quoted, mut escaped) = (0_usize, false, false);
        let ends = |(at, byte): (usize, u8)| {
            if quoted {
                let closes = byte == b'"' && !escaped;
                escaped = byte == b'\\' && !escaped;
                quoted = !closes;
                return (closes && depth == 0).then_some(at + 1);
            }
            match byte {
                b'"' => quoted = true,
                b'{' | b'[' => depth += 1,
                b',' | b'}' if depth == 0 => return Some(at),
                b'}' | b']' if depth > 0 => {
                    depth -= 1;
                    return (depth == 0).then_some(at + 1);
                }
                _ => {}
            }
            None
        };
        let end = rest.bytes().enumerate().find_map(ends);
        let token = &rest[..end.unwrap_or(rest.len())];
        json::parse(token.as_bytes()).ok().map(Some)
    };
    let refused = |token: &str| {
        format!("{member}: the judge's figure {token} is restated by no number of the record")
    };
    let within = |figure: &Value| {
        figure
            .as_f64()
            .is_some_and(|seconds| seconds <= MOST_S as f64)
    };
    match lines.iter().find_map(figure).flatten() {
        None | Some(Read::Null) => Ok(Value::Null),
        Some(Read::Integer(integer)) if integer <= MOST_S => Ok(integer.into()),
        Some(Read::Integer(integer)) => Err(refused(&integer.to_string())),
        Some(Read::Decimal(token)) => {
            (restated(&token).filter(within)).ok_or_else(|| refused(&token))
        }
        Some(_) => Err(format!("{member}: the judge's figure is no number")),
    }
}

/// The most seconds a recovery figure of `RECORD` states: 2^32. [`line_value`] refuses a figure above it, so the record states null there, and the checker of a record refuses one that states more (`judged`'s read of the two figures): the two read this one bound, so the checker refuses no figure that a run's record states. The checker also refuses a figure that is no whole count of microseconds, and no figure of this module is one: [`restated`] states a decimal of at most [`PLACES`] places below [`TIED_FROM`], and [`line_value`] an integer up to this bound, each the double nearest to a whole count of microseconds, and that count over 10^6 rounds to the same double.
pub(crate) const MOST_S: u64 = 1 << 32;

/// The bound of [`restated`]: 2^33. From it on two decimals of six places can read as one double that lies exactly between them. On such a tie, where the two are the shortest decimals that read as that double, the one this check states and the one the record's writer states differ in their last digit where the lower of the two decimals ends in an even digit, and are one decimal where it ends in an odd one: of `8589934592.007812` and `8589934592.007813` the check's formatter states the second and the writer the first, and of `8589934592.023437` and `8589934592.023438` both state the second.
const TIED_FROM: f64 = 8_589_934_592.0;

/// The most digits behind the point of a figure that [`restated`] states, its trailing zeros dropped: the places the judge writes a figure of seconds in. Two decimals of more places can read as one double below [`TIED_FROM`] as well: `536870912.0039062` and `536870912.0039063` both read as 2^29 + 2^-8, the check's formatter states the second and the record's writer the first.
const PLACES: usize = 6;

/// The double of `token`, a decimal as the cell's reader kept it, where that double restates the token: the token holds digits and one point alone, its fraction holds at most [`PLACES`] digits once its trailing zeros are dropped, its double lies below [`TIED_FROM`], and the shortest decimal that reads back as the double is the token with its trailing zeros, and a point left bare, dropped. `None` for every other token: one with a sign or an exponent, one whose digits a double rounds, one of more places, and one whose double lies at or above the bound, so the record states no figure outside either bound.
fn restated(token: &str) -> Option<Value> {
    let (whole, fraction) = token.split_once('.')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(whole) || !digits(fraction) {
        return None;
    }
    let kept = fraction.trim_end_matches('0');
    let number: f64 = token.parse().ok()?;
    if kept.len() > PLACES || number >= TIED_FROM {
        return None;
    }
    let shortest = match kept {
        "" => whole.to_owned(),
        kept => format!("{whole}.{kept}"),
    };
    (number.to_string() == shortest).then(|| number.into())
}

/// The target ids of `lines`, a judge's lines as a run relays them, in the lines' order: for each line the text between the head `MEASURE {"target": "` and the next quote, where `, ` follows that quote: the head by which [`renamed`] reads and writes a judge's line and by which [`amended`] takes the capture arm's lines. Nothing behind the head is read, so a line whose figure the cell's reader does not take, an integer past 64 bits among them, gives its id as every other relayed line does. A line of another head gives no id.
fn targets_of(lines: &[String]) -> Vec<String> {
    let target = |line: &String| {
        let rest = line.strip_prefix("MEASURE {\"target\": \"")?;
        let (id, rest) = rest.split_once('"')?;
        rest.starts_with(", ").then(|| id.to_owned())
    };
    lines.iter().filter_map(target).collect()
}

/// What a run's driver hands [`amended`] beside the run's end, its capture tenure and the capture judge's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Driven {
    /// The arm "none"'s saturation span, or `None` where its samples closed none.
    pub(crate) saturation: Option<Saturated>,
    /// The arm "none"'s closed spans, in the phases' order; empty where its samples closed none.
    pub(crate) spans: Vec<Phased>,
    /// The ids each arm owes a line of: those of the targets copies the run sealed, or of a run with no targets file.
    pub(crate) owed: Owed,
    /// The plan's restart span in seconds, which the judge's line of the first recovered hit reads where the span holds no recovered hit.
    pub(crate) restart_span_s: u64,
    /// The workload's open-loop rate.
    pub(crate) rate: u64,
    /// The install tick of the run's executable, which each relayed line carries as its member.
    pub(crate) install_run: usize,
}

/// The member `seen` of `RECORD`: for each of the two recovery figures, whether the arm "none"'s lines show that its event was seen, as true or false, or null where the run took no line that can show it. `told` says that the lines can show the events: the run was given no targets file and its end took lines of the arm "none"'s judge. `first` and `refill` are the two figures as [`line_value`] read them, and `refilled` says that the lines hold the line `refill-time`.
///
/// A recovered hit was seen where the figure of the first recovered hit lies below `restart_span_s`, the plan's restart span, and was not where the figure equals it: the judge's line reads the span's seconds where the span holds no recovered hit. It reads them for a hit that ends exactly at the span's end as well, so such a hit reads as not seen. A figure above the span is no figure of that judge, and `seen` states null for it, as for a line with no figure and for a figure that the record refuses to restate. The refill was seen where the lines hold the line `refill-time` with a figure the record states, which the judge prints only where the acknowledged fills hold every key of the population, and was not where the lines hold no such line.
fn seen(
    told: bool,
    (first, refill): (&Result<Value, String>, &Result<Value, String>),
    refilled: bool,
    restart_span_s: u64,
) -> Value {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let span = restart_span_s as f64;
    let hit = match first {
        Ok(figure) if told => {
            figure
                .as_f64()
                .and_then(|seconds| match seconds.partial_cmp(&span)? {
                    Less => Some(true),
                    Equal => Some(false),
                    Greater => None,
                })
        }
        _ => None,
    };
    let refill = match refill {
        _ if !told => None,
        Ok(figure) if refilled => (!figure.is_null()).then_some(true),
        Ok(_) => Some(false),
        Err(_) => None,
    };
    json!({"first_recovered_hit": hit, "refill_time": refill})
}

/// `amended` adds to a run's end what the case states beside the cell's record. `capture` is the capture tenure with its samples' digest, where one ran, and `judged` what its judge run gave; its record goes under `capture`. A successful `judged` holds the capture judge's lines already kept and renamed for the capture arm, as [`renamed`] gives them for [`CAPTURED`] and [`SUFFIX`] and as `measure::relayed` returns them, with no `members` yet. Of the lines it is handed `amended` takes those of the arm's measures under the suffix alone and adds the member to each: a judge's output handed as the judge printed it holds none, so it prints no line under the arm "none"'s names and none of a measure the capture arm did not run, and the arm reads as one whose judge printed none. Where the run ended with exit 0, the capture lines follow the arm "none"'s lines with the same member, and the record's count states the lines of both arms; a run that ended otherwise prints no line of either arm. The cell's record reads the verdict `none` only for a run that ended with exit 0 and no line, so a record that gains capture lines reads no verdict, as the cell's own reads with a line. `arms` states for each arm whether its lines were printed and, where they were withheld, one word of why. Beside them it states under `targets` the target ids of the lines the arm relayed, in their order, and under `owed` the ids of the rows it owes, as `driven.owed` holds them, or null. For the arm "none" the relayed ids are those of the lines in `ended.measures` as the cell's end took them, the lines of a run with no targets file that are no row of the arm among them; for the capture arm they are those of the lines added here, under the suffix; an arm that relayed no line states an empty list. `arms` states what the run's end selected ahead of the final seal: a record whose `unsynced` is not null, whose `exit` is not 0 or beside which no receipt stands shows no whole output, whatever `arms` reads. `first_recovered_hit` and `refill_time` hold the values of the lines of those names in `ended.measures`, the lines the run took from the arm "none"'s judge, in seconds as the judge wrote them, or null where `ended.measures` holds no line of the name or holds one whose figure [`line_value`] refuses: an end that took no line of that judge states null for both, whatever the judge wrote. A value is the judge's own figure. A figure is stated only at or below 2^32 seconds ([`MOST_S`]), the bound the record's checker holds it to, and a figure with a point only with at most six places behind its point once its trailing zeros are dropped; the record states none above that bound and none of more such places: from 2^33 on two figures of six places can read as one double, below it two figures of more places can, and on such a double the record's writer can state another last digit than the judge wrote. The judge's line of the first recovered hit reads the restart span's seconds where that span holds no recovered hit, so a value stated does not by itself show a recovered hit: `seen` states for each of the two figures whether its event was seen, as [`seen`] reads the lines against `driven.restart_span_s`. Each of its two members, `first_recovered_hit` and `refill_time`, is true where the event was seen, false where the lines show that it was not, and null where the run took no line that can show it: a run with a targets file, which the record states by a `targets_sha256` that is not null, an end that took no line of that judge, and a figure that the record does not restate. A hit that ends exactly at the restart span's end reads as not seen, and a first figure above the span is no figure of that judge and reads null. A run with a targets file states null for both figures: the arm "none"'s copy of that file holds the rows of its five measures and no row of either of these, so its judge prints no line of them. `saturation` holds the arm "none"'s saturation span, or null. `spans` holds one object for each closed span of the arm "none", in the phases' order, as `driven.spans` gives them: `phase`, `length_us` and the four counts as `saturation` states them, with `fills_refused` and `fills_failed`, the span's fills that the cache refused and that ended in an error; a run whose samples closed no span states an empty list. `capture`'s spans state no count of fills: a capture span carries none.
pub(crate) fn amended(
    mut ended: Ended,
    capture: Option<(&Captured, Option<&str>)>,
    judged: Option<&Result<Vec<String>, String>>,
    driven: Driven,
) -> Ended {
    let Driven {
        saturation,
        spans,
        owed,
        restart_span_s,
        rate,
        install_run,
    } = driven;
    let none = none_withheld(&ended);
    let relayed = targets_of(&ended.measures);
    let kind = ended.record["kind"].as_str().unwrap_or_default().to_owned();
    // The lines can show the two recovery events only in a run with no targets file whose end took lines of the arm "none"'s judge.
    let told = ended.record["targets_sha256"].is_null() && !ended.measures.is_empty();
    let refilled = relayed.contains(&format!("{kind}.refill-time"));
    let own = |line: &&String| {
        let named = |name: &&str| {
            line.starts_with(&format!(
                "MEASURE {{\"target\": \"{kind}.{name}{SUFFIX}\", "
            ))
        };
        CAPTURED.iter().any(named)
    };
    let kept = judged.map(|judged| match judged {
        Ok(lines) => Ok(lines.iter().filter(own).cloned().collect::<Vec<String>>()),
        Err(refusal) => Err(refusal.clone()),
    });
    let judged = kept.as_ref();
    let withheld = capture_withheld(capture, judged, ended.exit);
    let first = line_value(
        &ended.measures,
        &kind,
        ("first-recovered-hit", "first_recovered_hit"),
    );
    let refill = line_value(&ended.measures, &kind, ("refill-time", "refill_time"));
    ended.record["seen"] = seen(told, (&first, &refill), refilled, restart_span_s);
    let mut added = Vec::new();
    if let (None, Some(Ok(lines))) = (withheld, judged) {
        added = targets_of(lines);
        let lines = lines.iter().map(|line| membered(line, install_run));
        ended.measures.extend(lines);
        ended.record["measures"] = ended.measures.len().into();
        ended.record["verdict"] = Value::Null;
    }
    if let Some((captured, digest)) = capture {
        ended.record["capture"] = record(captured, digest, judged, rate);
    }
    ended.record["arms"] = json!({
        "none": {
            "printed": none.is_none(), "withheld": none,
            "targets": relayed, "owed": owed.none,
        },
        "capture": {
            "printed": withheld.is_none(), "withheld": withheld,
            "targets": added, "owed": owed.capture,
        },
    });
    // A figure that was refused is stated as null, as the figure of a line that cannot be read is.
    ended.record["first_recovered_hit"] = first.unwrap_or(Value::Null);
    ended.record["refill_time"] = refill.unwrap_or(Value::Null);
    ended.record["saturation"] = saturation.map_or(Value::Null, |span| span.json());
    ended.record["spans"] = spans
        .iter()
        .map(Phased::json)
        .collect::<Vec<Value>>()
        .into();
    ended
}
