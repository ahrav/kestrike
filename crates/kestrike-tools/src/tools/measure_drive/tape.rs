//! The reader of a tape, the output of `measure-tape tape`: a header, a `load` section of fills, an
//! `open` section of GETs at their offsets and a `saturation` section of GETs. A line is taken in
//! its written form alone, so a tape the reader takes is the text the tape's writer gives for its
//! rows: a number is its own digits, and a line holds no byte beside its values.
//!
//! A key holds one class on the whole tape, as the writer draws a class by the key: a GET of a key
//! of the load names the class of that key's fill. A key above the load's is the open section's
//! alone, and each is new: the first is the load's count and each later one is one more. So the
//! driver compares a hit with the sizes the key was put with, and a planned miss names a key the
//! tape has not named before. Whether such a GET misses is the cache's to answer: the tape holds
//! only that no row ahead of the GET names its key.

use super::plan::{Plan, digest_formed};

const KIND_MAX_BYTES: usize = 32;

/// One request of the tape with the sizes the plan holds for its class. `offset_us` is the open
/// section's offset of a steady request and 0 in the other sections.
///
/// The two sizes are private: a sibling file reads each and sets neither. So a request that
/// reaches a phase, a copy of one as well, holds the two sizes the tape's reader gave it: those
/// the plan holds for one class, whose sum, rounded up to a word of eight bytes, stays inside
/// the bound the plan holds a class to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub(super) offset_us: u64,
    pub(super) key: u64,
    metadata: usize,
    body: usize,
}

impl Request {
    pub(super) fn metadata(&self) -> usize {
        self.metadata
    }

    pub(super) fn body(&self) -> usize {
        self.body
    }
}

/// A tape read with a plan. `load` holds one fill for each key from 0 in the keys' order and at
/// least one, `saturation` holds as many rows as `load` and every key of it is a key of `load`,
/// request `i` of `steady` stands `floor(i * 1,000,000 / rate)` microseconds behind the phase's
/// begin, and every request holds the sizes `plan` holds for its key's one class. The tape's
/// header names the workload digest of `plan`.
///
/// The fields are private, so a `Tape` comes from [`Tape::read`] alone: no sibling file holds one
/// whose sections break these rules or whose plan is another than the one it was read with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tape {
    plan: Plan,
    kind: String,
    seed: u64,
    load: Vec<Request>,
    /// The first `rate * steady_s` rows of the open section.
    steady: Vec<Request>,
    saturation: Vec<Request>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Load,
    Open,
    Saturation,
}

impl Section {
    fn name(self) -> &'static str {
        match self {
            Section::Load => "load",
            Section::Open => "open",
            Section::Saturation => "saturation",
        }
    }
}

/// What the rows read so far fix for the rows behind them: the class of each key of the load, in
/// the keys' order, and the count of new keys the open section has named.
#[derive(Default)]
struct Keys {
    /// A plan holds at most 64 classes, so a class it holds sizes for fits in a byte.
    classes: Vec<u8>,
    fresh: u64,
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
    let kind_formed = (1..=KIND_MAX_BYTES).contains(&kind.len()) && kind.bytes().all(named);
    let formed = kind_formed && digest_formed(digest);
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

/// The count of rows an opening line of `section` holds and its rate. The open section alone
/// holds a rate, which is above 0; the rate of the other sections reads 0.
fn opening(line: &str, section: Section) -> Option<(u64, u64)> {
    let opening = format!("{{\"section\":\"{}\",\"rows\":", section.name());
    let counts = line.strip_prefix(opening.as_str())?.strip_suffix('}')?;
    match (counts.split_once(",\"rate\":"), section) {
        (Some((rows, rate)), Section::Open) => {
            let rate = number(rate).filter(|&rate| rate > 0)?;
            Some((number(rows)?, rate))
        }
        (None, Section::Load | Section::Saturation) => Some((number(counts)?, 0)),
        _ => None,
    }
}

/// Row `index` of `section` as a request, where `due` is the offset the row's place gives it in
/// the open section and `None` in the others. A row of the load is the fill of key `index` and
/// adds its class to `keys`; a GET of a key of the load names that key's class; and a GET of
/// another key stands in the open section and names the next new key.
fn request(
    line: &str,
    plan: &Plan,
    section: Section,
    index: u64,
    due: Option<u64>,
    keys: &mut Keys,
) -> Result<Request, &'static str> {
    let (offset, fill, key, class) = row(line).ok_or("no row of a tape")?;
    let loaded = usize::try_from(key).ok();
    let loaded = loaded.and_then(|at| keys.classes.get(at)).copied();
    let keyed = match section {
        Section::Load => key == index,
        Section::Open => true,
        Section::Saturation => loaded.is_some(),
    };
    if offset != due || fill != (section == Section::Load) || !keyed {
        return Err("a row outside the form of its section");
    }
    let sized = plan.sizes(class).zip(u8::try_from(class).ok());
    let ((metadata, body), class) = sized.ok_or("a class the plan holds no size for")?;
    match (section, loaded) {
        (Section::Load, _) => keys.classes.push(class),
        (_, Some(loaded)) if loaded == class => {}
        (_, Some(_)) => return Err("a class other than the class of its key's fill"),
        (_, None) => {
            let next = (keys.classes.len() as u64).checked_add(keys.fresh);
            if next != Some(key) {
                return Err("a new key that is not the next key above the load's");
            }
            keys.fresh += 1;
        }
    }
    Ok(Request {
        offset_us: due.unwrap_or(0),
        key,
        metadata,
        body,
    })
}

/// Reads one section's opening line and every row it counts, and returns the rows it keeps with
/// the section's rate, 0 outside the open section. The open section keeps its first
/// `rate * steady_s` rows, the ones the steady phase takes, and holds no room for the rows behind
/// them; the other sections keep every row.
fn section(
    lines: &mut Lines<'_>,
    plan: &Plan,
    section: Section,
    keys: &mut Keys,
) -> Result<(Vec<Request>, u64), String> {
    let name = section.name();
    let (at, line) = lines
        .next()
        .ok_or_else(|| format!("section {name} is absent"))?;
    let refused = || format!("line {}: no opening of section {name}", at + 1);
    let (rows, rate) = opening(line, section).ok_or_else(refused)?;
    if section == Section::Saturation && rows != keys.classes.len() as u64 {
        return Err(refused());
    }
    let kept = match section {
        Section::Open => rate.saturating_mul(plan.steady_s()),
        Section::Load | Section::Saturation => rows,
    };
    let mut read = Vec::new();
    for index in 0..rows {
        let short = || format!("section {name} ends ahead of its {rows} rows");
        let (at, line) = lines.next().ok_or_else(short)?;
        let refused = |what: &str| format!("line {}: {what}", at + 1);
        let due = match section {
            Section::Open => {
                let due = u128::from(index) * 1_000_000 / u128::from(rate);
                Some(u64::try_from(due).map_err(|_| refused("an offset past the clock"))?)
            }
            Section::Load | Section::Saturation => None,
        };
        let one = request(line, plan, section, index, due, keys).map_err(refused)?;
        if index < kept {
            read.push(one);
        }
    }
    Ok((read, rate))
}

impl Tape {
    /// Reads `text` with the sizes and the steady span of `plan`, which the tape keeps. A refusal
    /// names the first line that is out of the tape's form, a header that names another
    /// workload digest than the plan's, with both digests, a class the plan holds no size for,
    /// a key that names two classes, a new key out of its order, or an open section shorter than
    /// `rate * steady_s` rows.
    ///
    /// The reader holds the tape to the plan by the workload digest each names, ahead of the
    /// sections, so a plan and a tape made from two workload files run no request: the samples
    /// file names one digest, the workload's that gave the run its keys, its sizes, its
    /// concurrency and its spans. The digests are the two files' words. That each was computed
    /// from the bytes of the workload file is its maker's to see to.
    pub fn read(text: &str, plan: Plan) -> Result<Tape, String> {
        let ended = text.strip_suffix('\n');
        let ended = ended.ok_or("the tape ends with no line feed")?;
        let mut lines = ended.split('\n').enumerate();
        let first = lines.next().and_then(|(_, line)| header(line));
        let (kind, seed, workload_sha256) = first.ok_or("line 1: no header of a tape of form 1")?;
        if workload_sha256 != plan.workload_sha256() {
            return Err(format!(
                "line 1: the header names the workload digest {workload_sha256}, and the plan \
                 names {}",
                plan.workload_sha256()
            ));
        }
        let mut keys = Keys::default();
        let (load, _) = section(&mut lines, &plan, Section::Load, &mut keys)?;
        let (steady, rate) = section(&mut lines, &plan, Section::Open, &mut keys)?;
        let (saturation, _) = section(&mut lines, &plan, Section::Saturation, &mut keys)?;
        if let Some((at, _)) = lines.next() {
            return Err(format!("line {}: a line behind the last section", at + 1));
        }
        if load.is_empty() {
            return Err("the load section holds no row".to_owned());
        }
        let taken = rate.checked_mul(plan.steady_s());
        let taken = taken.and_then(|rows| usize::try_from(rows).ok());
        if taken != Some(steady.len()) {
            return Err("the open section is shorter than its rate times steady_s".to_owned());
        }
        Ok(Tape {
            plan,
            kind,
            seed,
            load,
            steady,
            saturation,
        })
    }

    pub(super) fn plan(&self) -> &Plan {
        &self.plan
    }

    pub(super) fn kind(&self) -> &str {
        &self.kind
    }

    pub(super) fn seed(&self) -> u64 {
        self.seed
    }

    pub(super) fn workload_sha256(&self) -> &str {
        self.plan.workload_sha256()
    }

    pub(super) fn load(&self) -> &[Request] {
        &self.load
    }

    pub(super) fn steady(&self) -> &[Request] {
        &self.steady
    }

    pub(super) fn saturation(&self) -> &[Request] {
        &self.saturation
    }
}
