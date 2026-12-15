//! The reader of a tape, the output of `measure-tape tape`: a header, a `load` section of fills, an
//! `open` section of GETs at their offsets and a `saturation` section of GETs. A line is taken in
//! its written form alone, so a tape the reader takes is the text the tape's writer gives for its
//! rows: a number is its own digits, and a line holds no byte beside its values.

use super::plan::Plan;

const KIND_MAX_BYTES: usize = 32;

/// One request of the tape with the sizes the plan holds for its class. `offset_us` is the open
/// section's offset of a steady request and 0 in the other sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub(super) offset_us: u64,
    pub(super) key: u64,
    pub(super) metadata: usize,
    pub(super) body: usize,
}

/// A tape read with a plan. `load` holds one fill for each key from 0 in the keys' order and at
/// least one, `saturation` holds as many rows as `load` and every key of it is a key of `load`,
/// request `i` of `steady` stands `floor(i * 1,000,000 / rate)` microseconds behind the phase's
/// begin, and every request holds the sizes `plan` holds for its class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tape {
    pub(super) plan: Plan,
    pub(super) kind: String,
    pub(super) seed: u64,
    pub(super) workload_sha256: String,
    pub(super) load: Vec<Request>,
    /// The first `rate * steady_s` rows of the open section.
    pub(super) steady: Vec<Request>,
    pub(super) saturation: Vec<Request>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Load,
    Open,
    Saturation { load_rows: u64 },
}

type Lines<'t> = std::iter::Enumerate<std::str::Split<'t, char>>;

fn number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let written = digits && (text == "0" || !text.starts_with('0'));
    written.then(|| text.parse().ok()).flatten()
}

fn header(line: &str) -> Option<(String, u64, String)> {
    let rest = line.strip_prefix("{\"form\":1,\"kind\":\"")?;
    let (kind, rest) = rest.split_once("\",\"seed\":")?;
    let (seed, rest) = rest.split_once(",\"workload_sha256\":\"")?;
    let digest = rest.strip_suffix("\"}")?;
    let named = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    let kind_formed = (1..=KIND_MAX_BYTES).contains(&kind.len()) && kind.bytes().all(named);
    let formed = kind_formed && digest.len() == 64 && digest.bytes().all(hex);
    let seed = number(seed).filter(|_| formed)?;
    Some((kind.to_owned(), seed, digest.to_owned()))
}

/// The values of a row `[offset,op,key,class,1]`: its offset, whether it is a fill, its key and its
/// class.
fn row(line: &str) -> Option<(Option<u64>, bool, u64, u64)> {
    let mut values = line.strip_prefix('[')?.strip_suffix(",1]")?.split(',');
    let offset = match values.next()? {
        "null" => None,
        digits => Some(number(digits)?),
    };
    let fill = match values.next()? {
        "\"fill\"" => true,
        "\"get\"" => false,
        _ => return None,
    };
    let (key, class) = (number(values.next()?)?, number(values.next()?)?);
    values
        .next()
        .is_none()
        .then_some((offset, fill, key, class))
}

/// Reads one section's opening line and its rows, and returns the rows with the section's rate, 0
/// outside the open section.
fn section(
    lines: &mut Lines<'_>,
    plan: &Plan,
    section: Section,
) -> Result<(Vec<Request>, u64), String> {
    let (name, open) = match section {
        Section::Load => ("load", false),
        Section::Open => ("open", true),
        Section::Saturation { .. } => ("saturation", false),
    };
    let absent = || format!("section {name} is absent");
    let (at, line) = lines.next().ok_or_else(absent)?;
    let refused = || format!("line {}: no opening of section {name}", at + 1);
    let opening = format!("{{\"section\":\"{name}\",\"rows\":");
    let counts = line.strip_prefix(opening.as_str());
    let counts = counts.and_then(|counts| counts.strip_suffix('}'));
    let counts = counts.ok_or_else(refused)?;
    // The open section alone holds a rate, which is above 0.
    let (rows, rate) = match counts.split_once(",\"rate\":") {
        Some((rows, rate)) if open => (number(rows), number(rate).filter(|&rate| rate > 0)),
        None if !open => (number(counts), Some(0)),
        _ => (None, None),
    };
    let (Some(rows), Some(rate)) = (rows, rate) else {
        return Err(refused());
    };
    if matches!(section, Section::Saturation { load_rows } if rows != load_rows) {
        return Err(refused());
    }
    let mut read = Vec::new();
    for index in 0..rows {
        let short = || format!("section {name} ends ahead of its {rows} rows");
        let (at, line) = lines.next().ok_or_else(short)?;
        let refused = |what: &str| format!("line {}: {what}", at + 1);
        let due = match open {
            true => {
                let due = u128::from(index) * 1_000_000 / u128::from(rate);
                Some(u64::try_from(due).map_err(|_| refused("an offset past the clock"))?)
            }
            false => None,
        };
        let (offset, fill, key, class) = row(line).ok_or_else(|| refused("no row of a tape"))?;
        let keyed = match section {
            Section::Load => key == index,
            Section::Open => true,
            Section::Saturation { load_rows } => key < load_rows,
        };
        if offset != due || fill != (section == Section::Load) || !keyed {
            return Err(refused("a row outside the form of its section"));
        }
        let class = usize::try_from(class).unwrap_or(usize::MAX);
        let sizes = (plan.metadata_bytes.get(class), plan.object_bytes.get(class));
        let (Some(&metadata), Some(&body)) = sizes else {
            return Err(refused("a class the plan holds no size for"));
        };
        read.push(Request {
            offset_us: due.unwrap_or(0),
            key,
            metadata,
            body,
        });
    }
    Ok((read, rate))
}

impl Tape {
    /// Reads `text` with the sizes and the steady span of `plan`, which the tape keeps. A refusal
    /// names the first line that is out of the tape's form, a class the plan holds no size for,
    /// or an open section shorter than `rate * steady_s` rows.
    pub fn read(text: &str, plan: Plan) -> Result<Tape, String> {
        let ended = text.strip_suffix('\n');
        let ended = ended.ok_or("the tape ends with no line feed")?;
        let mut lines = ended.split('\n').enumerate();
        let first = lines.next().and_then(|(_, line)| header(line));
        let (kind, seed, workload_sha256) = first.ok_or("line 1: no header of a tape of form 1")?;
        let (load, _) = section(&mut lines, &plan, Section::Load)?;
        let (mut steady, rate) = section(&mut lines, &plan, Section::Open)?;
        let load_rows = load.len() as u64;
        let (saturation, _) = section(&mut lines, &plan, Section::Saturation { load_rows })?;
        if let Some((at, _)) = lines.next() {
            return Err(format!("line {}: a line behind the last section", at + 1));
        }
        if load.is_empty() {
            return Err("the load section holds no row".to_owned());
        }
        let rows = rate.checked_mul(plan.steady_s);
        let rows = rows.and_then(|rows| usize::try_from(rows).ok());
        let rows = rows.filter(|&rows| rows <= steady.len());
        steady.truncate(rows.ok_or("the open section is shorter than its rate times steady_s")?);
        Ok(Tape {
            plan,
            kind,
            seed,
            workload_sha256,
            load,
            steady,
            saturation,
        })
    }
}
