//! What `measure` is given: the `KESTRIKE_CELL_*` variables and the keys of the workload file this crate reads.

use std::path::PathBuf;

use serde::Deserialize;

use super::ops::Class;
use super::owner::Shape;
use super::phases::Plan;

pub(crate) const USAGE: &str = "\
measure: one workload file against a bound EBS volume in five phases.
The owner runs from the kestrike test build under a fixture authority with harness-saved coverage;
no shipped binary serves here. A run overwrites the volume's metadata units and writes the workload's
objects inside KESTRIKE_CELL_BYTES, and removes the state directory's owner file and soak store: name a
disposable volume and a state directory of this cell alone.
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
  KESTRIKE_CELL_WC_MANIFEST  the write-combining manifest a bind checks, an absolute path
  KESTRIKE_CELL_WORKLOAD     the workload file, an absolute path
  KESTRIKE_CELL_SEED         one of the workload's seeds
  KESTRIKE_CELL_COMMIT       the commit the executable was built from, 40 lowercase hexadecimal digits
  KESTRIKE_CELL_TOOLS        the kestrike-tools binary, an absolute path
  KESTRIKE_CELL_TOP          the checkout the tools binary runs on, an absolute path
  KESTRIKE_CELL_CLASS        baseline, noise, characterization or candidate
  KESTRIKE_CELL_TARGETS      the targets file, an absolute path, with the class candidate and no other
Optional: KESTRIKE_ALLOW_NO_IOMMU=1 on a host with no guest IOMMU. A run the controller ends at its limit
there is a killed owner: reboot the host before the next bind. A run whose RECORD holds `unstopped` ended with a
driver's stop unproven and the device still bound: reboot the host before the next bind.
Exit 0: every phase ran and the judge exited 0. Exit 1: the bind or the tape was refused, a phase was cut,
an open or the release was refused, the teardown left a driver or the environment standing, the limit passed,
the judge exited otherwise, or the record did not sync; no MEASURE line. Exit 2: this text, with no effect.";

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

impl Inputs {
    /// # Errors
    ///
    /// The name of the first variable that is missing or malformed, in the usage text's order.
    pub(crate) fn read(var: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let name = |short: &str| format!("KESTRIKE_CELL_{short}");
        let text = |short: &str| var(&name(short)).ok_or_else(|| name(short));
        let number = |short: &str| {
            let text = text(short)?;
            let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
            (plain.then(|| text.parse::<u64>().ok()).flatten()).ok_or_else(|| name(short))
        };
        let path = |short: &str| {
            let path = PathBuf::from(text(short)?);
            (path.is_absolute())
                .then_some(path)
                .ok_or_else(|| name(short))
        };
        let held = |short: &str, holds: bool| holds.then_some(()).ok_or_else(|| name(short));
        let run = text("RUN")?;
        let word = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
        held(
            "RUN",
            (1..=64).contains(&run.len()) && run.bytes().all(word),
        )?;
        let cycle = number("CYCLE")?;
        let node = text("DEVICE")?;
        let plain =
            |node: &str| !node.is_empty() && node.bytes().all(|b| b.is_ascii_alphanumeric());
        held("DEVICE", node.strip_prefix("/dev/").is_some_and(plain))?;
        let device = PathBuf::from(node);
        let bytes = number("BYTES")?;
        held("BYTES", bytes > 0 && bytes.is_multiple_of(4096))?;
        let state = path("STATE")?;
        let limit_s = number("LIMIT_S")?;
        held("LIMIT_S", (1..=MAX_LIMIT_S).contains(&limit_s))?;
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

    pub(crate) fn volume_bytes(&self) -> u64 {
        self.sizes.volume_gib << 30
    }

    /// The plan of a run: a key for each object of the population and for each row of the open section, which bounds that section's misses.
    pub(crate) fn plan(&self, run: &str, bytes: u64, limit_us: u64) -> Option<Plan> {
        let (sizes, spans) = (&self.sizes, &self.durations);
        let rows = (self.rates.requests_per_second)
            .checked_mul(spans.steady_s.max(spans.restart_span_s))?;
        let classes = (sizes.metadata_bytes.iter().zip(&sizes.object_bytes))
            .map(|(&metadata, &body)| {
                Some(Class {
                    metadata: usize::try_from(metadata).ok()?,
                    body: usize::try_from(body).ok()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Plan {
            shape: Shape {
                bytes,
                keys: sizes.population_objects.checked_add(rows)?,
                classes,
                concurrency: self.rates.concurrency,
            },
            run: run.to_owned(),
            population: sizes.population_objects,
            rate: self.rates.requests_per_second,
            steady_s: spans.steady_s,
            saturation_s: spans.saturation_s,
            restart_span_s: spans.restart_span_s,
            refill_cap_s: spans.refill_cap_s,
            limit_us,
            samples_limit: super::samples::FILE_LIMIT,
        })
    }
}
