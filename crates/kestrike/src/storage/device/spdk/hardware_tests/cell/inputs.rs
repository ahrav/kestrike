//! What `measure` is given: the `KESTRIKE_CELL_*` variables and the keys of the workload file this crate reads.

use std::path::PathBuf;

use serde::Deserialize;

use super::ops::Class;
use super::owner::Shape;
use super::phases::Plan;

pub(crate) const USAGE: &str = "\
measure: one workload file against a bound EBS volume in five phases.
The owner runs from the kestrike test build under a fixture authority with harness-saved coverage;
no shipped binary serves here. Run the ignored case as root in the host's PID namespace:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::measure::measure --nocapture
Required variables:
  KESTRIKE_CELL_RUN          the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CYCLE        the cycle, a whole number
  KESTRIKE_CELL_DEVICE       the volume's block node, /dev/<name>
  KESTRIKE_CELL_BYTES        the bytes the owner may write: a multiple of 4096, sizes.volume_gib * 2^30,
                             and at least 4096 below the device's size
  KESTRIKE_CELL_STATE        the state directory: mode 0700 under root-only ancestors, outside /run
  KESTRIKE_CELL_LIMIT_S      seconds of CLOCK_MONOTONIC the command may take, 1 to 604800
  KESTRIKE_CELL_WC_MANIFEST  the write-combining manifest a bind checks
  KESTRIKE_CELL_WORKLOAD     the workload file
  KESTRIKE_CELL_SEED         one of the workload's seeds
  KESTRIKE_CELL_COMMIT       the commit the executable was built from, 40 hexadecimal digits
  KESTRIKE_CELL_TOOLS        the kestrike-tools binary
  KESTRIKE_CELL_TOP          the checkout the tools binary runs on
  KESTRIKE_CELL_CLASS        baseline, noise, characterization or candidate
  KESTRIKE_CELL_TARGETS      the targets file, with the class candidate and no other
Optional: KESTRIKE_ALLOW_NO_IOMMU=1 on a host with no guest IOMMU. A run that reaches its limit there is a
killed owner: reboot the host before the next bind.
Exit 0: every phase ran and the judge exited 0. Exit 1: a phase was cut, an open or the release was refused,
or the judge exited otherwise; no MEASURE line. Exit 2: this text, with no effect.";

const CLASSES: [&str; 4] = ["baseline", "noise", "characterization", "candidate"];
const MAX_LIMIT_S: u64 = 604_800;
const MAX_RECORD: u64 = 1024 * 1024 * 1024;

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
        let device = self.path("DEVICE")?;
        let node = (device.strip_prefix("/dev").ok()).and_then(|node| node.to_str());
        let plain =
            |node: &str| !node.is_empty() && node.bytes().all(|b| b.is_ascii_alphanumeric());
        Self::held("DEVICE", node.is_some_and(plain))?;
        Ok(device)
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
            (true, Some(_)) => Some(path("TARGETS")?),
            (false, None) => None,
            _ => return Err(name("TARGETS")),
        };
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sizes {
    object_bytes: Vec<u64>,
    metadata_bytes: Vec<u64>,
    weights: Vec<u64>,
    #[serde(rename = "large_object_bytes")]
    _large_object_bytes: u64,
    volume_gib: u64,
    population_objects: u64,
    #[serde(rename = "keys")]
    _keys: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rates {
    concurrency: u32,
    requests_per_second: u64,
    #[serde(rename = "miss_share")]
    _miss_share: serde_json::Number,
    #[serde(rename = "raw_flush")]
    _raw_flush: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Durations {
    steady_s: u64,
    saturation_s: u64,
    restart_span_s: u64,
    refill_cap_s: u64,
}

/// The keys of a workload file this crate reads; an unknown or repeated key is refused, and the sealed generator holds the file's whole rule.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Workload {
    pub(crate) kind: String,
    #[serde(rename = "inputs")]
    _inputs: Vec<serde_json::Value>,
    sizes: Sizes,
    rates: Rates,
    durations: Durations,
    pub(crate) seeds: Vec<u64>,
}

impl Workload {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let workload: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let (sizes, rates, spans) = (&workload.sizes, &workload.rates, &workload.durations);
        let classes = sizes.object_bytes.len();
        let spans = [
            spans.steady_s,
            spans.saturation_s,
            spans.restart_span_s,
            spans.refill_cap_s,
        ];
        let checks = [
            ("sizes", (1..=64).contains(&classes)),
            (
                "sizes.metadata_bytes",
                sizes.metadata_bytes.len() == classes,
            ),
            ("sizes.weights", sizes.weights.len() == classes),
            (
                "sizes.object_bytes",
                sizes.object_bytes.iter().all(|&bytes| bytes > 0),
            ),
            (
                "sizes.metadata_bytes",
                (sizes.object_bytes.iter().zip(&sizes.metadata_bytes)).all(|(&body, &metadata)| {
                    body.checked_add(metadata)
                        .is_some_and(|record| record <= MAX_RECORD)
                }),
            ),
            ("sizes.volume_gib", (1..1 << 20).contains(&sizes.volume_gib)),
            (
                "sizes.population_objects",
                (1..=1 << 32).contains(&sizes.population_objects),
            ),
            ("rates.concurrency", (1..=1024).contains(&rates.concurrency)),
            (
                "rates.requests_per_second",
                (1..=1_000_000).contains(&rates.requests_per_second),
            ),
            (
                "durations",
                spans.iter().all(|span| (1..=86_400).contains(span)),
            ),
            ("seeds", !workload.seeds.is_empty()),
        ];
        match checks.iter().find(|(_, holds)| !holds) {
            Some((key, _)) => Err(format!("{key} is out of its range")),
            None => Ok(workload),
        }
    }

    pub(crate) fn classes(&self) -> Option<Vec<Class>> {
        (self.sizes.metadata_bytes.iter())
            .zip(&self.sizes.object_bytes)
            .map(|(&metadata, &body)| {
                Some(Class {
                    metadata: usize::try_from(metadata).ok()?,
                    body: usize::try_from(body).ok()?,
                })
            })
            .collect()
    }

    pub(crate) fn weights(&self) -> &[u64] {
        &self.sizes.weights
    }

    pub(crate) fn volume_bytes(&self) -> u64 {
        self.sizes.volume_gib << 30
    }

    /// The plan of a run: a key for each object of the population and for each row of the open section, which bounds that section's misses.
    pub(crate) fn plan(&self, run: &str, bytes: u64, limit_us: u64) -> Option<Plan> {
        let (sizes, spans) = (&self.sizes, &self.durations);
        let rows = (self.rates.requests_per_second)
            .checked_mul(spans.steady_s.max(spans.restart_span_s))?;
        let classes = self.classes()?;
        Some(Plan {
            shape: Shape {
                bytes,
                keys: sizes.population_objects.checked_add(rows)?,
                classes,
                concurrency: self.rates.concurrency,
            },
            run: run.to_owned(),
            steady_s: spans.steady_s,
            saturation_s: spans.saturation_s,
            restart_span_s: spans.restart_span_s,
            refill_cap_s: spans.refill_cap_s,
            limit_us,
        })
    }
}
