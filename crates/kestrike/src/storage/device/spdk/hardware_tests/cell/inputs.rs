//! What `measure` is given: the `KESTRIKE_CELL_*` variables and the keys of the workload file this crate reads.

use std::collections::HashSet;
use std::path::PathBuf;

use super::json::{self, Field, Value};
use super::ops::{Class, Request};
use super::owner::Shape;
use super::phases::Plan;
use super::tape::Tape;
use super::timed::Row;
use crate::storage::EXTENT_PAYLOAD;

pub(crate) const USAGE: &str = "\
measure: one workload file against a bound EBS volume in five phases.
The owner runs from the kestrike test build under a fixture authority with harness-saved coverage;
no shipped binary serves here. A run overwrites the volume's metadata units and writes the workload's
objects inside KESTRIKE_CELL_BYTES, and removes the state directory's owner file and soak store: name a
disposable volume and a state directory of this cell alone. An admitted run removes the state directory's
cell-record and cell-samples of an earlier run ahead of the bind: save them before a retry.
Each tenure attaches with fixed bounds of this harness, whatever rates.concurrency reads: a command table of 8
over a requested SPDK queue depth of 10, 4 read commands, 1 metadata command, 2 reservation commands, a read-ahead
of 0 and buffers of 16384 bytes. RECORD states the bounds of the run's last attach under io.
Run the ignored case as root in the host's PID namespace:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::measure::measure --nocapture
Required variables:
  KESTRIKE_CELL_RUN          the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CYCLE        the cycle, a whole number
  KESTRIKE_CELL_DEVICE       the volume's block node, /dev/<name> with a name of letters and digits
  KESTRIKE_CELL_BYTES        the bytes the owner may write: a multiple of 4096, sizes.volume_gib * 2^30,
                             and at least 4096 below the device's size
  KESTRIKE_CELL_STATE        the state directory, an absolute path: mode 0700 under root-only ancestors,
                             outside /run
  KESTRIKE_CELL_LIMIT_S      seconds of CLOCK_MONOTONIC the command may take, 1 to 604800
  KESTRIKE_CELL_WC_MANIFEST  the write-combining manifest a bind checks, an absolute path: a regular file
                             owned by root and writable by root alone, its last name no symbolic link
  KESTRIKE_CELL_WORKLOAD     the workload file, an absolute path: a regular file, its last name no symbolic link
  KESTRIKE_CELL_SEED         one of the workload's seeds
  KESTRIKE_CELL_COMMIT       the commit the executable was built from, 40 lowercase hexadecimal digits
  KESTRIKE_CELL_TOOLS        the kestrike-tools binary, an ELF executable, an absolute path: a build with both
                             `measure-tape tape` and `measure-judge samples`; the judge first runs behind
                             the phases and the release
  KESTRIKE_CELL_TOP          the checkout the tools binary runs on, an absolute path
  KESTRIKE_CELL_CLASS        baseline, noise, characterization or candidate
  KESTRIKE_CELL_TARGETS      the targets file, an absolute path, with the class candidate and no other:
                             a regular file, its last name no symbolic link
Limits, the judge's own: a samples file of at most 8 GiB; a workload or targets file of at most 1 MiB;
at most 2^25 rows of one measure. A workload is refused here where sizes.population_objects, or
rates.requests_per_second times durations.steady_s or times durations.restart_span_s, is above 2^25.
Optional: KESTRIKE_ALLOW_NO_IOMMU=1 on a host with no guest IOMMU. A run the controller ends at its limit
there is a killed owner: reboot the host before the next bind. A run whose RECORD holds `unstopped` ended with a
driver's stop unproven and the device still bound: reboot the host before the next bind.
Exit 0: every phase ran and the judge exited 0. Exit 1: the bind or the tape was refused, a phase was cut,
an open or the release was refused, the teardown left a driver or the environment standing, the limit passed,
the judge exited otherwise, or the record did not sync; no MEASURE line. Exit 2: this text, with no effect.";

const CLASSES: [&str; 4] = ["baseline", "noise", "characterization", "candidate"];
const MAX_LIMIT_S: u64 = 604_800;
pub(crate) const MAX_RECORD: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Inputs {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) device: PathBuf,
    pub(crate) bytes: u64,
    pub(crate) state: PathBuf,
    pub(crate) limit_s: u64,
    pub(crate) wc_manifest: PathBuf,
    pub(crate) workload: PathBuf,
    pub(crate) seed: u64,
    pub(crate) commit: String,
    pub(crate) tools: PathBuf,
    pub(crate) top: PathBuf,
    pub(crate) class: String,
    pub(crate) targets: Option<PathBuf>,
}

pub(crate) struct Reader<'v>(pub(crate) &'v dyn Fn(&str) -> Option<String>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Base {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) device: PathBuf,
    pub(crate) bytes: u64,
    pub(crate) state: PathBuf,
    pub(crate) limit_s: u64,
    pub(crate) wc_manifest: PathBuf,
}

impl Reader<'_> {
    pub(crate) fn base(&self) -> Result<Base, String> {
        Ok(Base {
            run: self.run()?,
            cycle: self.number("CYCLE")?,
            device: self.device()?,
            bytes: self.bytes()?,
            state: self.path("STATE")?,
            limit_s: self.limit_s()?,
            wc_manifest: self.path("WC_MANIFEST")?,
        })
    }

    pub(crate) fn name(short: &str) -> String {
        format!("KESTRIKE_CELL_{short}")
    }

    pub(crate) fn set(&self, short: &str) -> Option<String> {
        (self.0)(&Self::name(short))
    }

    pub(crate) fn text(&self, short: &str) -> Result<String, String> {
        self.set(short).ok_or_else(|| Self::name(short))
    }

    pub(crate) fn number(&self, short: &str) -> Result<u64, String> {
        let text = self.text(short)?;
        let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        (plain.then(|| text.parse::<u64>().ok()).flatten()).ok_or_else(|| Self::name(short))
    }

    pub(crate) fn path(&self, short: &str) -> Result<PathBuf, String> {
        let path = PathBuf::from(self.text(short)?);
        (path.is_absolute())
            .then_some(path)
            .ok_or_else(|| Self::name(short))
    }

    pub(crate) fn held(short: &str, holds: bool) -> Result<(), String> {
        holds.then_some(()).ok_or_else(|| Self::name(short))
    }

    pub(crate) fn run(&self) -> Result<String, String> {
        let run = self.text("RUN")?;
        let word = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
        Self::held(
            "RUN",
            (1..=64).contains(&run.len()) && run.bytes().all(word),
        )?;
        Ok(run)
    }

    pub(crate) fn device(&self) -> Result<PathBuf, String> {
        let node = self.text("DEVICE")?;
        let plain =
            |node: &str| !node.is_empty() && node.bytes().all(|b| b.is_ascii_alphanumeric());
        Self::held("DEVICE", node.strip_prefix("/dev/").is_some_and(plain))?;
        Ok(PathBuf::from(node))
    }

    pub(crate) fn bytes(&self) -> Result<u64, String> {
        let bytes = self.number("BYTES")?;
        Self::held("BYTES", bytes > 0 && bytes.is_multiple_of(4096))?;
        Ok(bytes)
    }

    pub(crate) fn limit_s(&self) -> Result<u64, String> {
        let limit_s = self.number("LIMIT_S")?;
        Self::held("LIMIT_S", (1..=MAX_LIMIT_S).contains(&limit_s))?;
        Ok(limit_s)
    }
}

impl Inputs {
    pub(crate) fn base(&self) -> Base {
        Base {
            run: self.run.clone(),
            cycle: self.cycle,
            device: self.device.clone(),
            bytes: self.bytes,
            state: self.state.clone(),
            limit_s: self.limit_s,
            wc_manifest: self.wc_manifest.clone(),
        }
    }

    /// # Errors
    ///
    /// The name of the first variable that is missing or malformed, in the usage text's order.
    pub(crate) fn read(var: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let reader = Reader(var);
        let name = Reader::name;
        let text = |short: &str| reader.text(short);
        let number = |short: &str| reader.number(short);
        let path = |short: &str| reader.path(short);
        let held = Reader::held;
        let run = reader.run()?;
        let cycle = number("CYCLE")?;
        let device = reader.device()?;
        let bytes = reader.bytes()?;
        let state = path("STATE")?;
        let limit_s = reader.limit_s()?;
        let (wc_manifest, workload, seed) =
            (path("WC_MANIFEST")?, path("WORKLOAD")?, number("SEED")?);
        let commit = text("COMMIT")?;
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        held("COMMIT", commit.len() == 40 && commit.bytes().all(hex))?;
        let (tools, top, class) = (path("TOOLS")?, path("TOP")?, text("CLASS")?);
        held("CLASS", CLASSES.contains(&class.as_str()))?;
        let targets = match (class == "candidate", var(&name("TARGETS"))) {
            (true, Some(targets)) => Some(PathBuf::from(targets)),
            (false, None) => None,
            _ => return Err(name("TARGETS")),
        };
        let absolute = |targets: &PathBuf| targets.is_absolute();
        held("TARGETS", targets.as_ref().is_none_or(absolute))?;
        Ok(Self {
            run,
            cycle,
            device,
            bytes,
            state,
            limit_s,
            wc_manifest,
            workload,
            seed,
            commit,
            tools,
            top,
            class,
            targets,
        })
    }
}

const CLASSES_MAX: usize = 64;
const POPULATION_MAX: u64 = 1 << 32;
const CONCURRENCY_MAX: u32 = 1024;
const RATE_MAX: u64 = 1_000_000;
const DURATION_MAX_S: u64 = 86_400;
const SEED_LIMIT: u64 = 1 << 24;
const SHARE_DIGITS_MAX: usize = 9;
const KIND_MAX_BYTES: usize = 32;
const WEIGHT_SUM_MAX: u64 = 1 << 32;
const VOLUME_GIB_LIMIT: u64 = 1 << 20;
const MEASURE_ROWS_MAX: u64 = 1 << 25;
const TAPE_ROW_BYTES: u64 = 64;
const TAPE_HEAD_BYTES: u64 = 4096;

#[derive(Debug)]
pub(crate) struct Workload {
    pub(crate) kind: String,
    pub(crate) seeds: Vec<u64>,
    object_bytes: Vec<u64>,
    metadata_bytes: Vec<u64>,
    weights: Vec<u64>,
    volume_gib: u64,
    population_objects: u64,
    concurrency: u32,
    requests_per_second: u64,
    steady_s: u64,
    saturation_s: u64,
    restart_span_s: u64,
    refill_cap_s: u64,
}

fn integers(field: &Field<'_>, low: u64) -> Result<Vec<u64>, String> {
    let items = field.items()?;
    (items.iter().map(|item| item.integer(low, u64::MAX))).collect()
}

impl Workload {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let root = json::parse(bytes)?;
        let [kind, inputs, sizes, rates, durations, seeds] = Field::root(&root).members([
            "kind",
            "inputs",
            "sizes",
            "rates",
            "durations",
            "seeds",
        ])?;
        let named = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        let kind_text = kind.text()?;
        if !(1..=KIND_MAX_BYTES).contains(&kind_text.len()) || !kind_text.bytes().all(named) {
            return Err(
                kind.refuse("is not 1 to 32 bytes of lower-case ASCII letters, digits and hyphens")
            );
        }
        let mut paths = HashSet::new();
        for item in inputs.items()? {
            let [path, digest] = item.members(["path", "sha256"])?;
            match path.text()? {
                "" => return Err(path.refuse("is empty")),
                text if !paths.insert(text) => return Err(path.refuse("repeats an earlier item")),
                _ => {}
            }
            let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
            let sha256 = digest.text()?;
            if sha256.len() != 64 || !sha256.bytes().all(hex) {
                return Err(digest.refuse("is not 64 lowercase hexadecimal digits"));
            }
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
        let object_bytes = integers(&objects, 1)?;
        if !(1..=CLASSES_MAX).contains(&object_bytes.len()) {
            return Err(objects.refuse("is not 1 to 64 items, one per class"));
        }
        let per_class = |field: &Field<'_>| {
            let values = integers(field, 0)?;
            match values.len() == object_bytes.len() {
                true => Ok(values),
                false => Err(field.refuse("differs in length from sizes.object_bytes")),
            }
        };
        let metadata_bytes = per_class(&metadata)?;
        let weights_read = per_class(&weights)?;
        let sum: u128 = weights_read.iter().map(|&weight| u128::from(weight)).sum();
        if sum == 0 || sum > u128::from(WEIGHT_SUM_MAX) {
            return Err(weights.refuse("do not sum to a value from 1 to 4294967296"));
        }
        if !object_bytes.contains(&large.integer(1, u64::MAX)?) {
            return Err(large.refuse("is none of sizes.object_bytes"));
        }
        let volume_gib = volume.integer(1, VOLUME_GIB_LIMIT - 1)?;
        let population_objects = population.integer(1, POPULATION_MAX)?;
        if keys.text()? != "uniform" {
            return Err(keys.refuse("names a distribution other than uniform"));
        }

        let [concurrency, rate, miss_share, raw_flush] = rates.members([
            "concurrency",
            "requests_per_second",
            "miss_share",
            "raw_flush",
        ])?;
        let concurrency_read = concurrency.integer(1, u64::from(CONCURRENCY_MAX))?;
        let requests_per_second = rate.integer(1, RATE_MAX)?;
        let digits = match miss_share.value() {
            Value::Integer(0) => Some(""),
            Value::Decimal(token) => token.strip_prefix("0."),
            _ => None,
        };
        let share = |digits: &str| {
            digits.len() <= SHARE_DIGITS_MAX && digits.bytes().all(|byte| byte.is_ascii_digit())
        };
        if !digits.is_some_and(share) {
            return Err(miss_share.refuse("is not a decimal from 0 to below 1 in 0 to 9 digits"));
        }
        raw_flush.boolean()?;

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
                return Err(item.refuse("repeats an earlier item"));
            }
            read_seeds.push(seed);
        }
        if read_seeds.is_empty() {
            return Err(seeds.refuse("is empty"));
        }

        let record = |(&body, &metadata): (&u64, &u64)| {
            (body.checked_add(metadata)).is_some_and(|record| record <= MAX_RECORD)
        };
        if !object_bytes.iter().zip(&metadata_bytes).all(record) {
            return Err(metadata.refuse("with its class's object_bytes is above 1073741824"));
        }
        let spans =
            [("steady_s", steady_s), ("restart_span_s", restart_span_s)].map(|(key, span)| {
                let name = format!("rates.requests_per_second * durations.{key}");
                (name, requests_per_second.saturating_mul(span))
            });
        let [steady, restart] = spans;
        let population = ("sizes.population_objects".to_owned(), population_objects);
        let over = |(_, rows): &(String, u64)| *rows > MEASURE_ROWS_MAX;
        if let Some((name, rows)) = [population, steady, restart]
            .iter()
            .find(|count| over(count))
        {
            return Err(format!(
                "{name}: {rows} rows of one measure, above the judge's limit of {MEASURE_ROWS_MAX}"
            ));
        }
        Ok(Self {
            kind: kind_text.to_owned(),
            seeds: read_seeds,
            object_bytes,
            metadata_bytes,
            weights: weights_read,
            volume_gib,
            population_objects,
            concurrency: u32::try_from(concurrency_read).unwrap_or(CONCURRENCY_MAX),
            requests_per_second,
            steady_s,
            saturation_s,
            restart_span_s,
            refill_cap_s,
        })
    }

    pub(crate) fn classes(&self) -> Option<Vec<Class>> {
        (self.metadata_bytes.iter())
            .zip(&self.object_bytes)
            .map(|(&metadata, &body)| {
                Some(Class {
                    metadata: usize::try_from(metadata).ok()?,
                    body: usize::try_from(body).ok()?,
                })
            })
            .collect()
    }

    pub(crate) fn weights(&self) -> &[u64] {
        &self.weights
    }

    pub(crate) fn tape_bytes(&self) -> u64 {
        let open =
            (self.requests_per_second).saturating_mul(self.steady_s.max(self.restart_span_s));
        let rows = self
            .population_objects
            .saturating_mul(2)
            .saturating_add(open);
        rows.saturating_mul(TAPE_ROW_BYTES)
            .saturating_add(TAPE_HEAD_BYTES)
    }

    pub(crate) fn held(&self, shape: &Shape) -> Result<(), String> {
        let named = |error: String| format!("KESTRIKE_CELL_BYTES: {error}");
        shape.prefix().map_err(named)?;
        let held = shape.large_objects().map_err(named)?;
        let records = self.object_bytes.iter().zip(&self.metadata_bytes);
        let weighed = records
            .zip(&self.weights)
            .map(|((&body, &metadata), &weight)| {
                let large = body.saturating_add(metadata) > EXTENT_PAYLOAD;
                (u128::from(weight) * u128::from(large), u128::from(weight))
            });
        let (large, sum) = weighed.fold((0, 0), |(large, sum), (above, weight)| {
            (large + above, sum + weight)
        });
        let share = u128::from(self.population_objects) * large;
        let objects = share.checked_div(sum).unwrap_or(0);
        match objects > u128::from(held) {
            true => Err(format!(
                "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: {objects} of its objects are above one extent, and a tenure holds {held}"
            )),
            false => Ok(()),
        }
    }

    pub(crate) fn volume_bytes(&self) -> u64 {
        self.volume_gib << 30
    }

    pub(crate) fn plan(&self, run: &str, bytes: u64, limit_us: u64) -> Option<Plan> {
        let classes = self.classes()?;
        Some(Plan {
            shape: Shape {
                bytes,
                keys: self.population_objects,
                classes,
                concurrency: self.concurrency,
            },
            run: run.to_owned(),
            population: self.population_objects,
            rate: self.requests_per_second,
            steady_s: self.steady_s,
            saturation_s: self.saturation_s,
            restart_span_s: self.restart_span_s,
            refill_cap_s: self.refill_cap_s,
            limit_us,
            samples_limit: super::samples::FILE_LIMIT,
        })
    }

    /// `sized` budgets one key per population object plus one per new key of the tape's open section.
    pub(crate) fn sized(&self, plan: &Plan, tape: &Tape) -> Result<Plan, String> {
        let population = self.population_objects;
        let classes = plan.shape.classes.len();
        let rows = (self.requests_per_second)
            .checked_mul(self.steady_s.max(self.restart_span_s))
            .ok_or("the tape: the open section's rows")?;
        let counts = [&tape.load, &tape.open, &tape.saturation].map(|rows| rows.len() as u64);
        if counts != [population, rows, population] || tape.rate != self.requests_per_second {
            return Err(format!(
                "the tape: sections of {counts:?} rows at rate {}, and the workload gives {:?} at rate {}",
                tape.rate,
                [population, rows, population],
                self.requests_per_second
            ));
        }
        let fills =
            |(at, row): (usize, &Row)| row.request.key == at as u64 && row.request.class < classes;
        if let Some(at) = tape.load.iter().enumerate().position(|row| !fills(row)) {
            return Err(format!(
                "the tape: load row {at} is not the fill of key {at} in a class"
            ));
        }
        let filled = |request: &Request| {
            let row = usize::try_from(request.key)
                .ok()
                .and_then(|at| tape.load.get(at));
            row.is_some_and(|row| row.request.class == request.class)
        };
        let mut misses = 0u64;
        for (at, row) in tape.open.iter().enumerate() {
            let new = population.checked_add(misses) == Some(row.request.key);
            if new && row.request.class < classes {
                misses += 1;
            } else if !filled(&row.request) {
                return Err(format!(
                    "the tape: open row {at} reads key {} in class {}, which is neither a filled key in its class nor the next new key",
                    row.request.key, row.request.class
                ));
            }
        }
        if let Some(at) = tape.saturation.iter().position(|row| !filled(&row.request)) {
            return Err(format!(
                "the tape: saturation row {at} reads no filled key in its class"
            ));
        }
        let keys = population
            .checked_add(misses)
            .ok_or("the tape: the key count")?;
        let shape = Shape {
            keys,
            ..plan.shape.clone()
        };
        self.held(&shape)?;
        Ok(Plan {
            shape,
            ..plan.clone()
        })
    }
}
