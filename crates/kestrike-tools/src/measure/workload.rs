//! [`Workload::read`] validates a workload file, and [`Shape::read`] validates a shape record.

use std::collections::HashSet;
use std::fmt;
use std::ops::RangeInclusive;

use super::reader::{self, Fault, Value};
use super::sha256;

pub const CLASSES_MAX: usize = 64;
pub const POPULATION_MAX: u64 = 1 << 32;
pub const CONCURRENCY_MAX: u64 = 1024;
pub const RATE_MAX: u64 = 1_000_000;
pub const DURATION_MAX_S: u64 = 86_400;
pub const SEED_LIMIT: u64 = 1 << 24;
pub const SHARE_DIGITS_MAX: usize = 9;
pub const KIND_MAX_BYTES: usize = 32;
pub const WEIGHT_SUM_MAX: u64 = 1 << 32;
pub const RETIRED_UNITS_MAX: u64 = u32::MAX as u64;
pub const ATTACH_BUDGET_MIN: u64 = 1 << 28;
pub const ATTACH_BUDGET_MAX: u64 = 1 << 32;

/// `Shape::read` requires each of these members once and binds them in this order.
pub const SHAPE_MEMBERS: [&str; 6] = [
    "read_ops",
    "read_commands",
    "read_ahead",
    "buffer_bytes",
    "table_depth",
    "metadata_commands",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Unreadable(Fault),
    Missing,
    Unknown,
    Type(&'static str),
    Range { low: u64, high: u64 },
    Empty,
    Repeated,
    Digest,
    Classes { low: usize, high: usize },
    WeightSum,
    NotAClass,
    Distribution(String),
    Share,
    Shares,
    Budget,
    Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    path: String,
    problem: Problem,
}

impl Refusal {
    accessors!(copied {} borrowed { path: str, problem: Problem });
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.path.is_empty() {
            write!(f, "{}: ", self.path)?;
        }
        match &self.problem {
            Problem::Unreadable(fault) => write!(f, "{fault}"),
            Problem::Missing => write!(f, "the key is missing"),
            Problem::Unknown => write!(f, "the key is unknown"),
            Problem::Type(kind) => write!(f, "is not {kind}"),
            Problem::Range { low, high } => write!(f, "is not an integer from {low} to {high}"),
            Problem::Empty => write!(f, "is empty"),
            Problem::Repeated => write!(f, "repeats an earlier item"),
            Problem::Digest => write!(f, "is not 64 lowercase hexadecimal digits"),
            Problem::Classes { low, high } if low == high => {
                write!(f, "differs in length from sizes.object_bytes")
            }
            Problem::Classes { low, high } => {
                write!(f, "is not {low} to {high} items, one per class")
            }
            Problem::WeightSum => write!(f, "do not sum to a value from 1 to {WEIGHT_SUM_MAX}"),
            Problem::NotAClass => write!(f, "is none of sizes.object_bytes"),
            Problem::Distribution(name) => write!(f, "names {name:?}; the generator holds uniform"),
            Problem::Share => write!(f, "is not a decimal from 0 to below 1 in 0 to 9 digits"),
            Problem::Shares => write!(f, "sums with invalidate_share to more than 1"),
            Problem::Budget => write!(
                f,
                "is not a power of two from {ATTACH_BUDGET_MIN} to {ATTACH_BUDGET_MAX}"
            ),
            Problem::Kind => write!(
                f,
                "is not 1 to {KIND_MAX_BYTES} bytes of lower-case ASCII letters, digits and hyphens"
            ),
        }
    }
}

impl std::error::Error for Refusal {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    numerator: u64,
    denominator: u64,
}

impl Share {
    accessors!(copied { numerator: u64, denominator: u64 } borrowed {});
}

/// `Composition` holds the workload file's optional `composition` member. `retired_units` is from 1 to
/// [`RETIRED_UNITS_MAX`], the two shares sum to at most 1, and `attach_budget_bytes` is a power of two from
/// [`ATTACH_BUDGET_MIN`] to [`ATTACH_BUDGET_MAX`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Composition {
    retired_units: u64,
    invalidate_share: Share,
    replace_share: Share,
    attach_budget_bytes: u64,
}

impl Composition {
    accessors! {
        copied {
            retired_units: u64, invalidate_share: Share, replace_share: Share,
            attach_budget_bytes: u64,
        }
        borrowed {}
    }

    fn read(field: &Field<'_>) -> Result<Composition, Refusal> {
        let [retired, invalidate, replace, budget] = field.members([
            "retired_units",
            "invalidate_share",
            "replace_share",
            "attach_budget_bytes",
        ])?;
        let retired_units = retired.integer(1, RETIRED_UNITS_MAX)?;
        let (invalidate_share, replace_share) = (invalidate.share()?, replace.share()?);
        let scaled = |share: Share, other: Share| {
            u128::from(share.numerator) * u128::from(other.denominator)
        };
        let whole =
            u128::from(invalidate_share.denominator) * u128::from(replace_share.denominator);
        let sum = scaled(invalidate_share, replace_share) + scaled(replace_share, invalidate_share);
        if sum > whole {
            return Err(replace.refuse(Problem::Shares));
        }
        let admitted = |bytes: &u64| {
            (ATTACH_BUDGET_MIN..=ATTACH_BUDGET_MAX).contains(bytes) && bytes.is_power_of_two()
        };
        let attach_budget_bytes = match budget.value {
            Value::Integer(bytes) if admitted(bytes) => *bytes,
            _ => return Err(budget.refuse(Problem::Budget)),
        };
        Ok(Composition {
            retired_units,
            invalidate_share,
            replace_share,
            attach_budget_bytes,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    path: String,
    sha256: String,
}

impl Input {
    accessors!(copied {} borrowed { path: str, sha256: str });
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workload {
    sha256: String,
    kind: String,
    inputs: Vec<Input>,
    object_bytes: Vec<u64>,
    metadata_bytes: Vec<u64>,
    weights: Vec<u64>,
    large_object_bytes: u64,
    volume_gib: u64,
    population_objects: u64,
    concurrency: u64,
    requests_per_second: u64,
    miss_share: Share,
    raw_flush: bool,
    steady_s: u64,
    saturation_s: u64,
    restart_span_s: u64,
    refill_cap_s: u64,
    seeds: Vec<u64>,
    composition: Option<Composition>,
}

impl Workload {
    accessors! {
        copied {
            large_object_bytes: u64, volume_gib: u64, population_objects: u64, concurrency: u64,
            requests_per_second: u64, miss_share: Share, raw_flush: bool, steady_s: u64,
            saturation_s: u64, restart_span_s: u64, refill_cap_s: u64,
            composition: Option<Composition>,
        }
        borrowed {
            sha256: str, kind: str, inputs: [Input], object_bytes: [u64], metadata_bytes: [u64],
            weights: [u64], seeds: [u64],
        }
    }

    pub fn read(bytes: &[u8]) -> Result<Workload, Refusal> {
        let root = reader::parse(bytes).map_err(|fault| Refusal {
            path: String::new(),
            problem: Problem::Unreadable(fault),
        })?;
        let root = Field {
            value: &root,
            path: String::new(),
        };
        let ([kind, inputs, sizes, rates, durations, seeds], [composition]) = root.members_with(
            ["kind", "inputs", "sizes", "rates", "durations", "seeds"],
            ["composition"],
        )?;
        let composition = composition.as_ref().map(Composition::read).transpose()?;
        let kind_text = kind.text()?;
        let named = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        if kind_text.is_empty() || kind_text.len() > KIND_MAX_BYTES || !kind_text.bytes().all(named)
        {
            return Err(kind.refuse(Problem::Kind));
        }
        let kind = kind_text.to_owned();

        let mut read_inputs: Vec<Input> = Vec::new();
        let mut paths = HashSet::new();
        for item in inputs.items()? {
            let [path, digest] = item.members(["path", "sha256"])?;
            let path_text = path.nonempty()?;
            if !paths.insert(path_text) {
                return Err(path.refuse(Problem::Repeated));
            }
            let sha256 = digest.text()?;
            if !sha256::is_hex(sha256) {
                return Err(digest.refuse(Problem::Digest));
            }
            read_inputs.push(Input {
                path: path_text.to_owned(),
                sha256: sha256.to_owned(),
            });
        }

        let [objects, metadata, weights, large, volume, population, keys] = sizes.members([
            "object_bytes",
            "metadata_bytes",
            "weights",
            "large_object_bytes",
            "volume_gib",
            "population_objects",
            "keys",
        ])?;
        let object_bytes = objects.integers(1..=CLASSES_MAX, 1)?;
        let metadata_bytes = metadata.integers(object_bytes.len()..=object_bytes.len(), 0)?;
        let weights_read = weights.integers(object_bytes.len()..=object_bytes.len(), 0)?;
        let sum: u128 = weights_read.iter().map(|&weight| u128::from(weight)).sum();
        if sum == 0 || sum > u128::from(WEIGHT_SUM_MAX) {
            return Err(weights.refuse(Problem::WeightSum));
        }
        let large_object_bytes = large.integer(1, u64::MAX)?;
        if !object_bytes.contains(&large_object_bytes) {
            return Err(large.refuse(Problem::NotAClass));
        }
        let volume_gib = volume.integer(1, u64::MAX)?;
        let population_objects = population.integer(1, POPULATION_MAX)?;
        let distribution = keys.text()?;
        if distribution != "uniform" {
            return Err(keys.refuse(Problem::Distribution(distribution.to_owned())));
        }

        let [concurrency, rate, miss_share, raw_flush] = rates.members([
            "concurrency",
            "requests_per_second",
            "miss_share",
            "raw_flush",
        ])?;
        let concurrency = concurrency.integer(1, CONCURRENCY_MAX)?;
        let requests_per_second = rate.integer(1, RATE_MAX)?;
        let miss_share = miss_share.share()?;
        let raw_flush = raw_flush.boolean()?;

        let [steady, saturation, restart_span, refill_cap] =
            durations.members(["steady_s", "saturation_s", "restart_span_s", "refill_cap_s"])?;
        let steady_s = steady.integer(1, DURATION_MAX_S)?;
        let saturation_s = saturation.integer(1, DURATION_MAX_S)?;
        let restart_span_s = restart_span.integer(1, DURATION_MAX_S)?;
        let refill_cap_s = refill_cap.integer(1, DURATION_MAX_S)?;

        let mut read_seeds: Vec<u64> = Vec::new();
        let mut seen = HashSet::new();
        for item in seeds.items()? {
            let seed = item.integer(0, SEED_LIMIT - 1)?;
            if !seen.insert(seed) {
                return Err(item.refuse(Problem::Repeated));
            }
            read_seeds.push(seed);
        }
        if read_seeds.is_empty() {
            return Err(seeds.refuse(Problem::Empty));
        }

        Ok(Workload {
            sha256: sha256::hex(bytes),
            kind,
            inputs: read_inputs,
            object_bytes,
            metadata_bytes,
            weights: weights_read,
            large_object_bytes,
            volume_gib,
            population_objects,
            concurrency,
            requests_per_second,
            miss_share,
            raw_flush,
            steady_s,
            saturation_s,
            restart_span_s,
            refill_cap_s,
            seeds: read_seeds,
            composition,
        })
    }
}

struct Field<'v> {
    value: &'v Value,
    path: String,
}

/// `Shape` holds a shape record: one JSON object with exactly the members of `SHAPE_MEMBERS`, each
/// an integer in the range of its field's type. `sha256` is the SHA-256 of the record's bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    sha256: String,
    read_ops: u32,
    read_commands: u32,
    read_ahead: u8,
    buffer_bytes: u32,
    table_depth: u16,
    metadata_commands: u32,
}

impl Shape {
    accessors! { copied {
        read_ops: u32, read_commands: u32, read_ahead: u8, buffer_bytes: u32, table_depth: u16,
        metadata_commands: u32,
    } borrowed { sha256: str } }

    /// `read` requires a single JSON object whose members are exactly those in `SHAPE_MEMBERS`,
    /// each appearing once with an integer value in its field's type range.
    pub fn read(bytes: &[u8]) -> Result<Shape, Refusal> {
        let root = reader::parse(bytes).map_err(|fault| Refusal {
            path: String::new(),
            problem: Problem::Unreadable(fault),
        })?;
        let root = Field {
            value: &root,
            path: String::new(),
        };
        let [ops, commands, ahead, buffer, table, metadata] = root.members(SHAPE_MEMBERS)?;
        Ok(Shape {
            sha256: sha256::hex(bytes),
            read_ops: ops.whole(u32::MAX)?,
            read_commands: commands.whole(u32::MAX)?,
            read_ahead: ahead.whole(u8::MAX)?,
            buffer_bytes: buffer.whole(u32::MAX)?,
            table_depth: table.whole(u16::MAX)?,
            metadata_commands: metadata.whole(u32::MAX)?,
        })
    }
}

impl<'v> Field<'v> {
    fn refuse(&self, problem: Problem) -> Refusal {
        Refusal {
            path: self.path.clone(),
            problem,
        }
    }

    fn members<const N: usize>(&self, keys: [&str; N]) -> Result<[Field<'v>; N], Refusal> {
        self.members_with(keys, []).map(|(members, [])| members)
    }

    /// `members_with` returns the members of `keys` in order and one `Option` for each key of `optional`. It
    /// refuses a key outside both lists ahead of a missing key of `keys`.
    fn members_with<const N: usize, const M: usize>(
        &self,
        keys: [&str; N],
        optional: [&str; M],
    ) -> Result<([Field<'v>; N], [Option<Field<'v>>; M]), Refusal> {
        let Value::Object(members) = self.value else {
            return Err(self.refuse(Problem::Type("an object")));
        };
        let child = |key: &str| match self.path.is_empty() {
            true => key.to_owned(),
            false => format!("{}.{key}", self.path),
        };
        let plain = |key: &str| {
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        };
        if let Some((key, _)) = members
            .iter()
            .find(|(key, _)| !keys.contains(&key.as_str()) && !optional.contains(&key.as_str()))
        {
            return Err(Refusal {
                path: child(&if plain(key) {
                    key.clone()
                } else {
                    format!("{key:?}")
                }),
                problem: Problem::Unknown,
            });
        }
        let mut fields = Vec::with_capacity(N);
        for key in keys {
            let path = child(key);
            let Some((_, value)) = members.iter().find(|(name, _)| name == key) else {
                return Err(Refusal {
                    path,
                    problem: Problem::Missing,
                });
            };
            fields.push(Field { value, path });
        }
        let found = |key: &str| {
            let member = members.iter().find(|(name, _)| name == key);
            member.map(|(_, value)| Field {
                value,
                path: child(key),
            })
        };
        let fields = fields
            .try_into()
            .unwrap_or_else(|_| unreachable!("one field per key"));
        Ok((fields, optional.map(found)))
    }

    fn items(&self) -> Result<impl Iterator<Item = Field<'v>> + '_, Refusal> {
        let Value::Array(items) = self.value else {
            return Err(self.refuse(Problem::Type("an array")));
        };
        Ok(items.iter().enumerate().map(|(at, value)| Field {
            value,
            path: format!("{}[{at}]", self.path),
        }))
    }

    fn integer(&self, low: u64, high: u64) -> Result<u64, Refusal> {
        match self.value {
            Value::Integer(value) if (low..=high).contains(value) => Ok(*value),
            _ => Err(self.refuse(Problem::Range { low, high })),
        }
    }

    fn whole<T: Into<u64> + TryFrom<u64>>(&self, high: T) -> Result<T, Refusal> {
        let high = high.into();
        let range = || self.refuse(Problem::Range { low: 0, high });
        T::try_from(self.integer(0, high)?).map_err(|_| range())
    }

    fn integers(&self, length: RangeInclusive<usize>, low: u64) -> Result<Vec<u64>, Refusal> {
        let values = self
            .items()?
            .map(|item| item.integer(low, u64::MAX))
            .collect::<Result<Vec<u64>, Refusal>>()?;
        if !length.contains(&values.len()) {
            let (low, high) = length.into_inner();
            return Err(self.refuse(Problem::Classes { low, high }));
        }
        Ok(values)
    }

    fn text(&self) -> Result<&'v str, Refusal> {
        match self.value {
            Value::Text(text) => Ok(text),
            _ => Err(self.refuse(Problem::Type("a string"))),
        }
    }

    fn nonempty(&self) -> Result<&'v str, Refusal> {
        match self.text()? {
            "" => Err(self.refuse(Problem::Empty)),
            text => Ok(text),
        }
    }

    fn boolean(&self) -> Result<bool, Refusal> {
        match self.value {
            Value::Bool(value) => Ok(*value),
            _ => Err(self.refuse(Problem::Type("a boolean"))),
        }
    }

    fn share(&self) -> Result<Share, Refusal> {
        let digits = match self.value {
            Value::Integer(0) => Some(""),
            Value::Decimal(token) => token.strip_prefix("0."),
            _ => None,
        };
        let Some(digits) = digits.filter(|digits| {
            digits.len() <= SHARE_DIGITS_MAX && digits.bytes().all(|byte| byte.is_ascii_digit())
        }) else {
            return Err(self.refuse(Problem::Share));
        };
        Ok(Share {
            numerator: digits
                .bytes()
                .fold(0, |sum, digit| sum * 10 + u64::from(digit - b'0')),
            denominator: 10u64.pow(digits.len() as u32),
        })
    }
}

#[cfg(test)]
#[path = "workload_tests.rs"]
mod tests;
