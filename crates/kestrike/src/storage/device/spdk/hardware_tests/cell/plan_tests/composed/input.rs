use super::cell::inputs::{Reader, Workload};
use super::cell::json::{self, Field, Value};
use super::cell::ops::Op;
use super::cell::phases::Plan;
use super::cell::shape::{self, Arena};
use super::cell::timed::Row;
use super::cell::tools::sha256_of;
use super::file::{COMPOSED, FILE_LIMIT, ROW_BYTES, rows_within};
use super::plan::watermarked;
use super::tape::Taped;
use crate::storage::layout::ObjectGeometry;
use crate::storage::page_coverage::ENTRY_LEN;

pub(super) const MEMBER: &str = "composition";
pub(super) const YOUNG_KEYS: &str = "young_keys";
const YOUNG_KEYS_MAX: u64 = 1 << 32;
const RETIRED_UNITS_MAX: u64 = u32::MAX as u64;
const ATTACH_BUDGET_MIN: u64 = 1 << 28;
const ATTACH_BUDGET_MAX: u64 = 1 << 32;
const SHARE_DIGITS_MAX: usize = 9;

/// A share is a numerator over a power of ten.
pub(super) type Share = (u64, u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Member {
    pub(super) retired_units: u64,
    pub(super) invalidate_share: Share,
    pub(super) replace_share: Share,
    pub(super) attach_budget: usize,
    /// The measuring cell's watermark reserves `spare_slots` for a fill phase in addition to one free slot.
    pub(super) spare_slots: usize,
}

/// `load` and `reads` select fill phases independently. Selected phases share the `seconds` setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Fills {
    pub(super) load: bool,
    pub(super) reads: bool,
    pub(super) seconds: u64,
}

impl Fills {
    pub(super) const VARIABLE: &'static str = "FILLS";
    pub(super) const SECONDS: &'static str = "FILLS_S";
    pub(super) const RULE: &'static str = "load, reads or load,reads";
    const SECONDS_RULE: &'static str =
        "1 to 3600 seconds in digits alone, beside a set KESTRIKE_CELL_FILLS";
    const SECONDS_UNSET: u64 = 120;
    const SECONDS_MAX: u64 = 3600;

    /// `named` rejects `KESTRIKE_CELL_FILLS` values outside `load`, `reads`, and `load,reads`. Setting `KESTRIKE_CELL_FILLS_S` requires a selected phase and a digits-only value in `1..=3600`.
    pub(super) fn named(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Self, String> {
        let reader = Reader(var);
        let (load, reads) = match reader.set(Self::VARIABLE)?.as_deref() {
            None => (false, false),
            Some("load") => (true, false),
            Some("reads") => (false, true),
            Some("load,reads") => (true, true),
            Some(other) => return Err(Reader::refused(Self::VARIABLE, other, Self::RULE)),
        };
        let stated = reader.set(Self::SECONDS)?;
        let seconds = match (load || reads, stated.as_deref()) {
            (false, None) => 0,
            (true, None) => Self::SECONDS_UNSET,
            (asked, Some(text)) => {
                let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
                let seconds = plain.then(|| text.parse::<u64>().ok()).flatten();
                let inside = |seconds: &u64| asked && (1..=Self::SECONDS_MAX).contains(seconds);
                seconds
                    .filter(inside)
                    .ok_or_else(|| Reader::refused(Self::SECONDS, text, Self::SECONDS_RULE))?
            }
        };
        Ok(Self {
            load,
            reads,
            seconds,
        })
    }

    pub(super) fn any(&self) -> bool {
        self.load || self.reads
    }

    pub(super) fn words(&self) -> Vec<&'static str> {
        let words = [(self.load, "load"), (self.reads, "reads")];
        (words.into_iter())
            .filter_map(|(asked, word)| asked.then_some(word))
            .collect()
    }
}

/// The bytes a warm attach charges for a coverage table of `keys` entries, one entry a key: slots of
/// `ENTRY_LEN` bytes in groups of eight with one control word a group, a power of two of groups with at most
/// seven eighths of their slots full, and a count and a flag for each of the 65,535 pages a shard can hold.
pub(super) fn history(keys: u64) -> Option<usize> {
    let wanted = usize::try_from(keys).ok()?.checked_mul(8)? / 7 + 1;
    let groups = wanted.div_ceil(8).checked_next_power_of_two()?.max(2);
    let paged = usize::from(u16::MAX) * (size_of::<usize>() + size_of::<bool>());
    let grouped = size_of::<u64>() + 8 * ENTRY_LEN;
    groups.checked_mul(grouped)?.checked_add(paged)
}

impl Member {
    /// `room` returns `attach_budget` less the [`history`] of `population` keys, or `None` where the history
    /// exceeds it.
    pub(super) fn room(&self, population: u64) -> Option<usize> {
        self.attach_budget.checked_sub(history(population)?)
    }

    fn whole(&self) -> bool {
        let (invalidate, replace) = (self.invalidate_share, self.replace_share);
        let scaled = |share: Share, other: Share| u128::from(share.0) * u128::from(other.1);
        scaled(invalidate, replace) + scaled(replace, invalidate)
            == u128::from(invalidate.1) * u128::from(replace.1)
    }

    pub(super) fn admits(&self, op: Op, loaded: bool) -> bool {
        match op {
            Op::Get => !(loaded && self.whole()),
            Op::Invalidate => self.invalidate_share.0 > 0,
            Op::Fill => self.replace_share.0 > 0,
        }
    }
}

fn portion(field: &Field<'_>) -> Result<Share, String> {
    let digits = match field.value() {
        Value::Integer(0) => Some(""),
        Value::Decimal(token) => token.strip_prefix("0."),
        _ => None,
    };
    let plain = |digits: &&str| {
        digits.len() <= SHARE_DIGITS_MAX && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    match digits.filter(plain) {
        Some(digits) => {
            let numerator = digits
                .bytes()
                .fold(0, |sum, digit| sum * 10 + u64::from(digit - b'0'));
            Ok((numerator, 10u64.pow(digits.len() as u32)))
        }
        None => Err(field.refuse("is not a decimal from 0 to below 1 in 0 to 9 digits")),
    }
}

fn member(field: &Field<'_>) -> Result<(Member, Option<u64>), String> {
    let required = [
        "retired_units",
        "invalidate_share",
        "replace_share",
        "attach_budget_bytes",
    ];
    let ([retired, invalidate, replace, budget], [young]) =
        field.members_with(required, [YOUNG_KEYS])?;
    let young = young.map(|young| young.integer(1, YOUNG_KEYS_MAX));
    let young = young.transpose()?;
    let retired_units = retired.integer(1, RETIRED_UNITS_MAX)?;
    let (invalidate_share, replace_share) = (portion(&invalidate)?, portion(&replace)?);
    let scaled = |share: Share, other: Share| u128::from(share.0) * u128::from(other.1);
    let whole = u128::from(invalidate_share.1) * u128::from(replace_share.1);
    if scaled(invalidate_share, replace_share) + scaled(replace_share, invalidate_share) > whole {
        return Err(replace.refuse("sums with invalidate_share to more than 1"));
    }
    let admitted = |bytes: &u64| {
        (ATTACH_BUDGET_MIN..=ATTACH_BUDGET_MAX).contains(bytes) && bytes.is_power_of_two()
    };
    let attach_budget = match budget.value() {
        Value::Integer(bytes) if admitted(bytes) => usize::try_from(*bytes).ok(),
        _ => None,
    };
    let attach_budget = attach_budget.ok_or_else(|| {
        budget.refuse(&format!(
            "is not a power of two from {ATTACH_BUDGET_MIN} to {ATTACH_BUDGET_MAX}"
        ))
    })?;
    let member = Member {
        retired_units,
        invalidate_share,
        replace_share,
        attach_budget,
        spare_slots: 0,
    };
    Ok((member, young))
}

struct Back<'t> {
    bytes: &'t [u8],
    at: usize,
}

impl Back<'_> {
    fn text(&mut self, word: &[u8]) -> Option<()> {
        while self.at > 0 && matches!(self.bytes[self.at - 1], b' ' | b'\t' | b'\n' | b'\r') {
            self.at -= 1;
        }
        self.bytes[..self.at].ends_with(word).then(|| {
            self.at -= word.len();
        })
    }
}

/// `cut` returns the byte range from the comma preceding the final `composition` member through its closing brace, inclusive. The backward scan relies on the rightmost `{` opening the `composition` value.
fn cut(text: &str) -> Option<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let mut back = Back {
        bytes,
        at: bytes.len(),
    };
    back.text(b"}")?;
    back.text(b"}")?;
    let end = back.at + 1;
    back.at = bytes[..back.at].iter().rposition(|&byte| byte == b'{')?;
    back.text(b":")?;
    back.text(format!("\"{MEMBER}\"").as_bytes())?;
    back.text(b",")?;
    Some(back.at..end)
}

pub(super) struct Split {
    pub(super) plain: String,
    pub(super) member: Member,
    /// `young` holds `composition.young_keys`. A file without the key yields `None`.
    pub(super) young: Option<u64>,
    rest: Value,
}

/// `split` removes the final `composition` member and returns the remaining JSON text, the decoded `Member`, and the parsed value of the remaining text.
pub(super) fn split(bytes: &[u8]) -> Result<Split, String> {
    let root = json::parse(bytes)?;
    let Value::Object(mut members) = root else {
        return Err("is not an object".to_owned());
    };
    let Some(at) = members.iter().position(|(key, _)| key == MEMBER) else {
        return Err(format!("{MEMBER}: the key is missing"));
    };
    if at + 1 != members.len() {
        return Err(format!("{MEMBER}: the member is not the file's last"));
    }
    let last = Value::Object(members.split_off(at));
    let [field] = Field::root(&last).members([MEMBER])?;
    let (member, young) = member(&field)?;
    let rest = Value::Object(members);
    let unplain = || format!("{MEMBER}: its text is not a plain last member");
    let text = std::str::from_utf8(bytes).map_err(|_| unplain())?;
    let range = cut(text).ok_or_else(unplain)?;
    let plain = format!("{}{}", &text[..range.start], &text[range.end..]);
    match json::parse(plain.as_bytes()) {
        Ok(left) if left == rest => Ok(Split {
            plain,
            member,
            young,
            rest,
        }),
        _ => Err(unplain()),
    }
}

fn miss_share(rest: &Value) -> Share {
    let member = |value: &Value, name: &str| match value {
        Value::Object(members) => (members.iter())
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone()),
        _ => None,
    };
    let share = member(rest, "rates").and_then(|rates| member(&rates, "miss_share"));
    let digits = match &share {
        Some(Value::Decimal(token)) => token.strip_prefix("0."),
        _ => None,
    };
    let plain = |digits: &&str| {
        digits.len() <= SHARE_DIGITS_MAX && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    digits.filter(plain).map_or((0, 1), |digits| {
        let numerator = digits
            .bytes()
            .fold(0, |sum, digit| sum * 10 + u64::from(digit - b'0'));
        (numerator, 10u64.pow(digits.len() as u32))
    })
}

#[derive(Debug)]
pub(super) struct Composed {
    pub(super) workload: Workload,
    pub(super) member: Member,
    pub(super) sha256: String,
    miss_share: Share,
    /// Under the planned turn the owner evicts at the plan's watermarks and a new key's fill takes an evicted slot, so a tenure's table holds `population + spare_slots` keys.
    evicting: bool,
    /// With `Some(young)`, each open row of a loaded key and each saturation row asks one of the load's last `young` keys.
    young: Option<u64>,
}

impl Composed {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let split = split(bytes)?;
        let workload = Workload::parse(split.plain.as_bytes())?;
        let [population, ..] = workload.tape_rows();
        if let Some(young) = split.young.filter(|&young| young > population) {
            return Err(format!(
                "{MEMBER}.{YOUNG_KEYS}: {young} keys are more than the {population} of sizes.population_objects"
            ));
        }
        Ok(Self {
            workload,
            member: split.member,
            sha256: sha256_of(bytes),
            miss_share: miss_share(&split.rest),
            evicting: false,
            young: split.young,
        })
    }

    pub(super) fn young_keys(&self) -> Option<u64> {
        self.young
    }

    pub(super) fn turned(&mut self, planned: bool) {
        self.evicting = planned;
    }

    fn charged(&self, plan: &Plan) -> Result<[u128; 4], String> {
        let named = |error: String| format!("KESTRIKE_CELL_WORKLOAD: {error}");
        let (_, bare, _) = plan.shape.plan(false).map_err(named)?;
        let record = bare.record();
        let (mut charged, mut weights, mut largest) = (0u128, 0u128, 0u64);
        for (class, &weight) in plan.shape.classes.iter().zip(self.workload.weights()) {
            let geometry = ObjectGeometry::new(class.staged() as u64, &record);
            let units = geometry
                .map(|geometry| geometry.total_units())
                .ok_or_else(|| named("classes: a record past the object limit".to_owned()))?;
            charged += u128::from(units) * u128::from(weight);
            weights += u128::from(weight);
            largest = largest.max(units);
        }
        let payload = bare.geometry().payload_units();
        let offered = payload.saturating_sub(bare.volume().reserve_units);
        Ok([charged, weights, u128::from(largest), u128::from(offered)])
    }

    pub(super) fn held(&self, plan: &Plan) -> Result<(), String> {
        let named = |error: String| format!("KESTRIKE_CELL_WORKLOAD: {error}");
        let [charged, weights, largest, offered] = self.charged(plan)?;
        let in_flight = u128::from(plan.shape.filling()) + 1;
        let room = in_flight * largest;
        if u128::from(self.member.retired_units) < room {
            let count = match plan.shape.values().fills {
                Some(_) => "the fills in flight",
                None => "rates.concurrency",
            };
            return Err(named(format!(
                "composition.retired_units: {} units are below the {room} that {count} + 1 = {in_flight} objects of the largest class's {largest} units hold",
                self.member.retired_units
            )));
        }
        watermarked(&plan.shape, false, self.member.retired_units, 0).map_err(named)?;
        let need = u128::from(plan.population) * charged;
        if need > offered * weights {
            let fits = |population: u64| {
                let mut sized = plan.clone();
                (sized.population, sized.shape.keys) = (population, population);
                let fitted = self.charged(&sized);
                fitted.is_ok_and(|[charged, weights, _, offered]| {
                    u128::from(population) * charged <= offered * weights
                })
            };
            let (mut low, mut high) = (0, plan.population);
            while high - low > 1 {
                let middle = low + (high - low) / 2;
                match fits(middle) {
                    true => low = middle,
                    false => high = middle,
                }
            }
            return Err(named(format!(
                "sizes.population_objects: its {} objects charge {} units at the weighted mean of their classes, and a tenure's payload offers {offered}: the largest population that fits is {low}",
                plan.population,
                need.div_ceil(weights.max(1)),
            )));
        }
        self.roomed(plan)
    }

    fn marked(&self, plan: &Plan) -> Result<super::plan::Watermarked, String> {
        let Member {
            retired_units,
            spare_slots,
            ..
        } = self.member;
        watermarked(&plan.shape, false, retired_units, spare_slots)
    }

    pub(super) fn spared(&mut self, fills: Fills, filling: u32) -> Result<(), String> {
        let in_flight = usize::try_from(filling).ok();
        let retired = usize::try_from(self.member.retired_units).ok();
        let spare = (in_flight.zip(retired))
            .and_then(|(in_flight, retired)| in_flight.checked_add(retired));
        let uncounted =
            || "KESTRIKE_CELL_WORKLOAD: the spare slots pass the host's word".to_owned();
        self.member.spare_slots = match fills.any() {
            true => spare.ok_or_else(uncounted)?,
            false => 0,
        };
        Ok(())
    }

    pub(super) fn counted(&self) -> Option<[u64; 4]> {
        let [population, rows, _] = self.workload.tape_rows();
        let spare = u64::try_from(self.member.spare_slots).ok()?;
        if self.evicting {
            return Some([population.checked_add(spare)?, 0, 0, spare]);
        }
        let (share, of) = self.miss_share;
        let expected = (u128::from(rows) * u128::from(share)).div_ceil(u128::from(of));
        let expected = u64::try_from(expected).ok()?;
        let root = rows.isqrt();
        let above = (root + u64::from(root * root < rows)).checked_mul(4)?;
        let count = population.checked_add(expected)?.checked_add(above)?;
        Some([count.checked_add(spare)?, expected, above, spare])
    }

    pub(super) fn planned(&self, plan: &Plan) -> Result<(), String> {
        let uncounted = || "KESTRIKE_CELL_WORKLOAD: the tape's keys pass 64 bits".to_owned();
        let [count, expected, above, spare] = self.counted().ok_or_else(uncounted)?;
        let holds = |keys: u64| {
            let mut sized = plan.clone();
            sized.shape.keys = keys;
            if self.evicting {
                sized.population = keys.saturating_sub(spare);
            }
            self.attached(&sized)
        };
        let Err(refused) = holds(count) else {
            return Ok(());
        };
        let least = match self.evicting {
            true => spare.saturating_add(1),
            false => plan.population.saturating_add(spare),
        };
        let (mut low, mut high) = (least, count);
        let most = match holds(low) {
            Err(_) => "none".to_owned(),
            Ok(()) => {
                while high - low > 1 {
                    let middle = low + (high - low) / 2;
                    match holds(middle) {
                        Ok(()) => low = middle,
                        Err(_) => high = middle,
                    }
                }
                low.to_string()
            }
        };
        if self.evicting {
            return Err(format!(
                "{refused}: under KESTRIKE_CELL_TURN=plan the input check plans {count} keys, the {} of the population and {spare} spare slots, since the fill behind a get of a new key takes a slot that an eviction freed, and the largest count that this plan holds, the population and those spare slots, is {most}",
                plan.population
            ));
        }
        Err(format!(
            "{refused}: the input check plans {count} keys, the {} of the population, {expected} expected new keys of the open rows, {above} above them and {spare} spare slots, and the largest count that this plan holds is {most}",
            plan.population
        ))
    }

    pub(super) fn attached(&self, plan: &Plan) -> Result<(), String> {
        let named = |error: String| format!("KESTRIKE_CELL_WORKLOAD: {error}");
        self.marked(plan).map_err(named)?;
        self.roomed(plan)
    }

    fn roomed(&self, plan: &Plan) -> Result<(), String> {
        let named = |error: String| format!("KESTRIKE_CELL_WORKLOAD: {error}");
        let room = self.member.room(plan.population).ok_or_else(|| {
            named(format!(
                "composition.attach_budget_bytes: the invalidation history of {} keys, a coverage table of {} bytes, exceeds the budget of {} bytes",
                plan.population,
                history(plan.population).map_or_else(|| "uncounted".to_owned(), |bytes| bytes.to_string()),
                self.member.attach_budget
            ))
        })?;
        shape::held(&plan.shape, room, Arena::Cell)
    }

    pub(super) fn sized(&self, plan: &Plan, tape: &Taped) -> Result<Plan, String> {
        self.sized_within(plan, tape, FILE_LIMIT)
    }

    pub(super) fn sized_within(
        &self,
        plan: &Plan,
        tape: &Taped,
        limit: usize,
    ) -> Result<Plan, String> {
        self.sized_over(plan, tape, (limit, true))
    }

    pub(super) fn sized_over(
        &self,
        plan: &Plan,
        tape: &Taped,
        (limit, restarts): (usize, bool),
    ) -> Result<Plan, String> {
        let [population, rows, _] = self.workload.tape_rows();
        let classes = plan.shape.classes.len();
        let counts = [tape.load(), tape.open()].map(|rows| rows.len() as u64);
        if counts != [population, rows] || tape.rate() != plan.rate {
            return Err(format!(
                "the tape: sections of {counts:?} load and open rows at rate {}, and the workload gives {:?} at rate {}",
                tape.rate(),
                [population, rows],
                plan.rate
            ));
        }
        let weights = self.workload.weights();
        let weighted =
            |class: usize| class < classes && weights.get(class).is_some_and(|&weight| weight > 0);
        if let Some(at) = (tape.load().iter()).position(|row| !weighted(row.request.class)) {
            return Err(format!(
                "the tape: load row {at} is not the fill of key {at} in a class with a weight"
            ));
        }
        let filled = |row: &Row| {
            let load = usize::try_from(row.request.key)
                .ok()
                .and_then(|at| tape.load().get(at));
            load.is_some_and(|load| load.request.class == row.request.class)
        };
        let oldest = self
            .young
            .map_or(0, |young| population.saturating_sub(young));
        let old = |row: &Row| row.request.key < oldest;
        let aged = |section: &str, at: usize, row: &Row| {
            format!(
                "the tape: {section} row {at} asks key {}, below the last {} keys of the load that {MEMBER}.{YOUNG_KEYS} states",
                row.request.key,
                population - oldest
            )
        };
        let mut keys = population;
        let steady = plan.rate.saturating_mul(plan.steady_s);
        let restart = plan.rate.saturating_mul(plan.restart_span_s);
        let mut written = 0u64;
        for (at, row) in tape.open().iter().enumerate() {
            if !self
                .member
                .admits(row.request.op, row.request.key < population)
            {
                return Err(match row.request.op {
                    Op::Get => format!(
                        "the tape: open row {at} gets a loaded key, and the member's two shares sum to 1, at which the tape's writer words each such row as an invalidate or a replace"
                    ),
                    _ => format!(
                        "the tape: open row {at} holds an invalidate or a replace, and the member's share of that word is 0"
                    ),
                });
            }
            if row.request.op != Op::Get {
                let at = at as u64;
                written += u64::from(at < steady) + u64::from(restarts && at < restart);
            }
            let writers = at as u64 + 2;
            if row.request.op == Op::Fill && row.request.version != writers {
                return Err(format!(
                    "the tape: open row {at} holds a replace at version {}, and the tape's writer gives that row's replace version {writers}",
                    row.request.version
                ));
            }
            let new = tape.got(at) && row.request.key == keys;
            if new && self.miss_share.0 > 0 && weighted(row.request.class) {
                keys = keys.saturating_add(1);
            } else if !filled(row) {
                return Err(format!(
                    "the tape: open row {at} reads key {} in class {}, which is neither a filled key in its class nor a get of the next new key under a miss share in a class with a weight",
                    row.request.key, row.request.class
                ));
            } else if old(row) {
                return Err(aged("open", at, row));
            }
        }
        if let Some(at) = tape.saturation().iter().position(|row| !filled(row)) {
            return Err(format!(
                "the tape: saturation row {at} reads no filled key in its class"
            ));
        }
        if let Some((at, row)) = (tape.saturation().iter().enumerate()).find(|(_, row)| old(row)) {
            return Err(aged("saturation", at, row));
        }
        if written > rows_within(limit) {
            let spans = match restarts {
                true => "steady and the restart's span hold",
                false => "steady holds",
            };
            return Err(format!(
                "the tape: {spans} {written} invalidate and replace rows, which at {ROW_BYTES} bytes a row pass the {limit} bytes of {COMPOSED}"
            ));
        }
        let spare = u64::try_from(self.member.spare_slots).unwrap_or(u64::MAX);
        let mut sized = plan.clone();
        let held = match self.evicting {
            true => population,
            false => keys,
        };
        sized.shape.keys = held.saturating_add(spare);
        Ok(sized)
    }
}
