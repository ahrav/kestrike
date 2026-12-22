//! The open-loop hit gate's client cell: GETs of the host pair owner's records leave on a
//! fixed schedule of intended send times, and each sample runs from its intended send to the
//! client turn that decided the GET. `bash scripts/tool.sh hit-gate judge` judges the samples.
//!
//! - INTENDED-SEND: request `i` is intended at `start + floor(i * 1_000_000 / rate)` microseconds;
//!   a GET the client admits later, behind its request slots or receive buffers, keeps its
//!   intended time, so client queueing counts in its latency. A sample also records its first
//!   attempt, the first pass of the loop at or after the intended time, so the generator's own
//!   lateness is read apart from the wait for a slot.
//! - VERIFIED-END: a sample ends at the end of the client turn whose poll decided the GET, the
//!   first turn after which the client reports its outcome; the client decides a GET complete
//!   only after its own identity, length and integrity checks, and the cell compares every
//!   fragment of a complete GET with the record it generates itself, so a complete GET with
//!   other bytes fails the cell.
//! - SOURCE-TAG: each sample carries its stratum (hit, miss, refused or error) and the label
//!   [`SOURCE`] of the run's one routed owner. Every sample carries that label, so the cell
//!   observes no residual-owner traffic.
//!
//! The cell runs as the client role of the `hit-gate` profile beside
//! `net::host_pair_tests::the_owner_serves_the_volume`, with the host pair's inputs and
//! `KESTRIKE_HIT_WORKLOAD` (a name of [`WORKLOADS`]), `KESTRIKE_HIT_RATE` (GETs per
//! second, at most 1,000,000, so intended times strictly increase), `KESTRIKE_HIT_REQUESTS`
//! (1 to [`MAX_REQUESTS`]), `KESTRIKE_HIT_SEED` (the seed `bash scripts/tool.sh hit-gate schedule`
//! prints for the campaign), `KESTRIKE_HIT_PREVIOUS` (the SHA-256 the previous run of the
//! campaign's cell printed, or `none` for its first run) and `KESTRIKE_HIT_SAMPLES`, an
//! absolute path at which no entry exists, in a directory whose every ancestor only root or the
//! running user can write. The cell checks that directory and creates the file, refusing an
//! existing entry or a link at the path, before it brings up a device. It writes one header line
//! with the plan and the client host's wall-clock time when its sample clock started, in
//! milliseconds, then one line
//! `[intended_us, attempted_us, admitted_us, end_us, record, stratum, source]` per
//! GET in request order. After it prints the samples' digest, the cell goes quiet for one GET, as
//! the owner's quiet drain check needs, and keeps GETs in flight until the owner's close ends
//! one, as the owner's close check needs.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::*;
use crate::net::ena_hardware_tests::{hex, private_parent};
use crate::storage::seeded::SplitMix64;

/// The most GETs one run plans, which bounds the samples the cell reserves before it brings up a
/// device.
pub(super) const MAX_REQUESTS: u64 = 1 << 22;

/// The highest rate the cell accepts, at which consecutive intended times differ by one microsecond.
const MAX_RATE: u64 = 1_000_000;

/// The label of the run's one routed owner, its index in the client's route.
pub(super) const SOURCE: usize = 0;

/// A request mix over [`RECORDS`]: request `i` reads record `n` with probability
/// `weights[n] / sum(weights)`.
pub(super) struct Workload {
    pub(super) name: &'static str,
    pub(super) weights: [u64; RECORDS.len()],
}

/// The workloads the cell runs, which the manifest's `qualification.workloads` repeats: every
/// record at equal weight, and the large-object workload of the 241,011-byte record alone.
pub(super) const WORKLOADS: [Workload; 2] = [
    Workload {
        name: "request-weighted",
        weights: [1, 1, 1, 1],
    },
    Workload {
        name: "large-object",
        weights: [0, 0, 1, 0],
    },
];

/// One run's schedule: `requests` GETs at `rate` per second, records drawn from `workload` by `seed`.
pub(super) struct Plan {
    pub(super) workload: &'static Workload,
    pub(super) rate: u64,
    pub(super) requests: u64,
    pub(super) seed: u64,
    /// The SHA-256 the previous run of the cell printed, or `none`, which chains a cell's runs in
    /// the order they ran.
    pub(super) previous: String,
    /// The client host's wall clock when the sample clock started, a diagnostic the judge does
    /// not order by.
    pub(super) started_unix_ms: u64,
}

/// How one GET ended, as the judge strata name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stratum {
    Hit,
    Miss,
    Refused,
    Error,
}

impl Stratum {
    fn of(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Complete => Self::Hit,
            Outcome::Missing => Self::Miss,
            Outcome::Pressure(_) => Self::Refused,
            Outcome::Failed(_) | Outcome::Incomplete(_) => Self::Error,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Refused => "refused",
            Self::Error => "error",
        }
    }
}

/// One GET's sample. `attempted_us` is the first pass of the loop at or after the intended time,
/// and `admitted_us` the pass at which the client admitted the GET. `decided_us` is the client's
/// own decision time, the start of the deciding poll; the samples file records `end_us`, the end
/// of that turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sample {
    pub(super) intended_us: u64,
    pub(super) attempted_us: u64,
    pub(super) admitted_us: u64,
    pub(super) end_us: u64,
    pub(super) decided_us: u64,
    pub(super) record: usize,
    pub(super) stratum: Stratum,
}

impl Plan {
    /// The plan of `workload` at `rate` for `requests` GETs, or the reason the judge could not
    /// bind it: an unknown workload, a rate outside 1 to [`MAX_RATE`], a request
    /// count outside 1 to [`MAX_REQUESTS`], or a `previous` other than `none` or a lowercase SHA-256.
    pub(super) fn checked(
        workload: &str,
        rate: u64,
        requests: u64,
        seed: u64,
        previous: String,
    ) -> Result<Self, String> {
        let workload = WORKLOADS
            .iter()
            .find(|known| known.name == workload)
            .ok_or_else(|| format!("no workload is named {workload}"))?;
        if !(1..=MAX_RATE).contains(&rate) {
            return Err(format!("rate {rate} is outside 1 to {MAX_RATE}"));
        }
        if !(1..=MAX_REQUESTS).contains(&requests) {
            return Err(format!(
                "{requests} requests are outside 1 to {MAX_REQUESTS}"
            ));
        }
        let digest = previous.len() == 64
            && previous
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if previous != "none" && !digest {
            return Err(format!(
                "previous {previous:?} is neither none nor a SHA-256"
            ));
        }
        Ok(Self {
            workload,
            rate,
            requests,
            seed,
            previous,
            started_unix_ms: unix_ms(),
        })
    }

    fn from_env() -> Self {
        let var = |name: &str| {
            std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module docs"))
        };
        let number = |name: &str| {
            var(name)
                .parse::<u64>()
                .unwrap_or_else(|_| panic!("{name} is a number"))
        };
        Self::checked(
            &var("KESTRIKE_HIT_WORKLOAD"),
            number("KESTRIKE_HIT_RATE"),
            number("KESTRIKE_HIT_REQUESTS"),
            number("KESTRIKE_HIT_SEED"),
            var("KESTRIKE_HIT_PREVIOUS"),
        )
        .unwrap_or_else(|reason| panic!("the KESTRIKE_HIT_* plan is refused: {reason}"))
    }

    pub(super) fn intended_us(&self, start_us: u64, i: u64) -> u64 {
        start_us + u64::try_from(u128::from(i) * 1_000_000 / u128::from(self.rate)).unwrap()
    }

    /// Request `i`'s record: the first draw of [`SplitMix64`] seeded with `seed + i`, modulo the
    /// weight sum, names the record whose cumulative weight range holds it.
    pub(super) fn record(&self, i: u64) -> usize {
        let mut draw = SplitMix64::new(self.seed.wrapping_add(i))
            .below(self.workload.weights.iter().sum::<u64>());
        for (n, &weight) in self.workload.weights.iter().enumerate() {
            if draw < weight {
                return n;
            }
            draw -= weight;
        }
        unreachable!("a draw below the weight sum lies in one record's range")
    }

    /// Writes the samples file to `out`, the plan's header line then one line per sample, and
    /// returns the lowercase SHA-256 of the bytes written.
    ///
    /// # Errors
    ///
    /// When a write to `out` fails.
    pub(super) fn write_samples(
        &self,
        out: &mut impl std::io::Write,
        samples: &[Sample],
    ) -> std::io::Result<String> {
        let header = serde_json::json!({
            "workload": self.workload.name,
            "records": RECORDS,
            "weights": self.workload.weights,
            "rate": self.rate,
            "requests": self.requests,
            "seed": self.seed,
            "previous": self.previous,
            "slots": SLOTS,
            "source": SOURCE,
            "started_unix_ms": self.started_unix_ms,
        });
        let mut hasher = Sha256::new();
        let mut line = format!("{header}\n");
        hasher.update(line.as_bytes());
        out.write_all(line.as_bytes())?;
        for sample in samples {
            line.clear();
            writeln!(
                line,
                "[{},{},{},{},{},\"{}\",{SOURCE}]",
                sample.intended_us,
                sample.attempted_us,
                sample.admitted_us,
                sample.end_us,
                sample.record,
                sample.stratum.name(),
            )
            .unwrap();
            hasher.update(line.as_bytes());
            out.write_all(line.as_bytes())?;
        }
        Ok(hex(&hasher.finalize()))
    }
}

fn unix_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    u64::try_from(since.expect("the clock is past the epoch").as_millis()).unwrap()
}

/// Creates the samples file at `path`, readable and writable by its owner only. The open fails
/// for an existing entry, a link at the path included, so an earlier run's file is never
/// truncated and no link is followed.
///
/// # Errors
///
/// As for the open.
fn create_samples(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// A GET in flight: its id, record, intended, first-attempt and admitted times, the end of the
/// turn that decided it and the client's own decision time once one did, how many bytes it took,
/// and whether every byte matched its record.
struct Flight {
    id: RequestId,
    record: usize,
    intended_us: u64,
    attempted_us: u64,
    admitted_us: u64,
    decided: Option<(u64, u64)>,
    taken: usize,
    exact: bool,
}

/// Runs one client turn, then stamps every GET in `flights` that the turn decided with the
/// turn's end and the client's decision time.
fn turn<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    flights: &mut [Flight],
) {
    pump.turn(client);
    let turn_end_us = pump.now_us();
    for flight in flights.iter_mut().filter(|f| f.decided.is_none()) {
        if let Some(terminal) = crate::net::arm23::api(|| client.terminal(flight.id)) {
            flight.decided = Some((turn_end_us, terminal.decided_us));
        }
    }
}

/// Runs `plan` against the routed owner and appends one sample per GET to `samples`, in request
/// order. Each pass first stamps every GET whose intended time has passed with the pass's time,
/// its first attempt, then admits the stamped GETs in order as far as the client admits them,
/// then polls once, stamps the GETs that poll decided and settles them. A GET that waits behind
/// the client's slots keeps the stamp of the pass that first reached it. The stamps of the GETs
/// not yet admitted are reserved for the whole plan before the first intended send. The
/// expected records are generated before the first intended send, and each fragment is compared
/// in place with its record's bytes, so no GET's latency includes a record's generation or copy.
/// The final sort reorders in place.
///
/// # Panics
///
/// When the client refuses a GET for a cause other than pressure, a complete GET delivers
/// bytes other than its record, or a terminal observation loses the intended time.
pub(super) fn open_loop<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    pump: &mut impl Pump<'m, D>,
    plan: &Plan,
    wait_us: u64,
    samples: &mut Vec<Sample>,
) {
    let expected: Vec<Vec<u8>> = (0..RECORDS.len()).map(record).collect();
    let mut due = VecDeque::with_capacity(usize::try_from(plan.requests).unwrap());
    let start_us = pump.now_us();
    let (mut next, mut reached, mut flights) = (0, 0, Vec::<Flight>::new());
    let cap = crate::net::arm26::FLIGHTS.get() as usize;
    while next < plan.requests || !flights.is_empty() {
        let now = pump.now_us();
        while reached < plan.requests && plan.intended_us(start_us, reached) <= now {
            due.push_back(now);
            reached += 1;
        }
        let open71 = crate::net::arm71::gate(flights.is_empty());
        while let Some(&attempted_us) = due.front() {
            if !open71 {
                break;
            }
            if cap != 0 && flights.len() >= cap {
                break;
            }
            let record =
                crate::net::arm26::record(&plan.workload.weights, plan.seed, next, plan.record(next));
            let intended_us = plan.intended_us(start_us, next);
            let key = crate::net::arm70::pick(record, plan.seed, next, key(u8::try_from(record).unwrap() + 1));
            match crate::net::arm23::api(|| client.get_intended(key, 64, BODY_CAP as u32, intended_us, now, wait_us)) {
                Ok(id) => {
                    crate::net::arm26::admitted(record);
                    crate::net::arm70::admitted(next);
                    crate::net::arm71::admitted();
                    crate::net::arm29::admitted();
                    crate::net::arm48::admitted(record);
                    flights.push(Flight {
                        id,
                        record,
                        intended_us,
                        attempted_us,
                        admitted_us: now,
                        decided: None,
                        taken: 0,
                        exact: true,
                    })
                }
                Err(GetRefused::RequestPressure | GetRefused::ReceivePressure) => break,
                Err(refused) => panic!("GET {next} refused {refused:?}"),
            }
            due.pop_front();
            next += 1;
        }
        crate::net::arm71::shut();
        turn(client, pump, &mut flights);
        let mut i = 0;
        while i < flights.len() {
            let flight = &mut flights[i];
            while let Some(fragment) = crate::net::arm23::api(|| client.take(flight.id)) {
                assert_eq!(fragment.offset(), flight.taken as u64, "in order");
                let bytes = fragment.bytes();
                flight.exact &= expected[flight.record]
                    .get(flight.taken..flight.taken + bytes.len())
                    .is_some_and(|want| crate::net::arm27::equal(want, bytes));
                flight.taken += bytes.len();
                crate::net::arm23::api(|| drop(fragment));
            }
            let Some((end_us, decided_us)) = flight.decided else {
                i += 1;
                continue;
            };
            let flight = flights.swap_remove(i);
            let terminal = crate::net::arm23::api(|| client.terminal(flight.id)).expect("a decided GET");
            assert_eq!(
                terminal.intended_us, flight.intended_us,
                "the terminal keeps the intended send"
            );
            let stratum = Stratum::of(terminal.outcome);
            if stratum == Stratum::Hit {
                assert!(
                    flight.exact && flight.taken == expected[flight.record].len(),
                    "a hit's bytes are its record"
                );
            }
            while !crate::net::arm23::api(|| client.retire(flight.id)) {
                turn(client, pump, &mut flights);
            }
            samples.push(Sample {
                intended_us: flight.intended_us,
                attempted_us: flight.attempted_us,
                admitted_us: flight.admitted_us,
                end_us,
                decided_us,
                record: flight.record,
                stratum,
            });
        }
    }
    samples.sort_unstable_by_key(|sample| sample.intended_us);
}

#[test]
#[ignore = "needs the host pair's devices, the owner's volume once scripts/bind-holders.sh showed no process holds it, bound by kestrike-bind, named by KESTRIKE_MAPPINGS, and the KESTRIKE_HIT_* plan"]
fn the_client_drives_the_open_loop_hit_gate() {
    let plan = Plan::from_env();
    let path = std::env::var("KESTRIKE_HIT_SAMPLES")
        .expect("set KESTRIKE_HIT_SAMPLES; see the module docs");
    let path = Path::new(&path);
    assert!(
        path.is_absolute(),
        "KESTRIKE_HIT_SAMPLES is an absolute path"
    );
    private_parent(path).unwrap_or_else(|directory| {
        panic!("{directory:?} on the samples path is writable by another user")
    });
    let file = create_samples(path).expect("the samples file is created new");
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(usize::try_from(plan.requests).unwrap())
        .expect("the samples fit in memory");
    let (mappings, lock) = mappings();
    let owner = [(peer(), OWNER_PORT)];
    served_alone(&mappings, lock, (CLIENT_PORT, &owner), |dataplane| {
        drive(dataplane, plan, file, samples)
    });
}

fn drive<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    mut plan: Plan,
    file: std::fs::File,
    mut samples: Vec<Sample>,
) -> EnaPort<'e> {
    let Dataplane {
        transport: burst,
        view,
        ..
    } = dataplane;
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 24)).unwrap();
    let mut pump = Wall::new();
    plan.started_unix_ms = unix_ms();
    let mut client = client(
        client_index(),
        view,
        &releases,
        Box::default(),
        burst,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the session opened");
    open_loop(&mut client, &mut pump, &plan, WAIT_US, &mut samples);
    let mut out = std::io::BufWriter::new(file);
    let digest = plan
        .write_samples(&mut out, &samples)
        .expect("the samples file is written");
    let file = out.into_inner().expect("the samples file is flushed");
    file.sync_all().expect("the samples file is synced");
    let hits = samples
        .iter()
        .filter(|sample| sample.stratum == Stratum::Hit)
        .count();
    eprintln!(
        "observe: hit-gate samples {} hits {hits} sha256 {digest}",
        samples.len()
    );
    abandon(&mut client, &mut pump, WAIT_US);
    let n = 2;
    until_closed(&mut client, &mut pump, key(n as u8 + 1), 64, &record(n));
    let (report, burst) = client.close(pump.now_us());
    eprintln!("close {report:?}");
    burst.into_port()
}

/// Draws follow the weights: a zero-weight record is never read, and over 4,000 draws each
/// record of positive weight takes strictly between three quarters and five quarters of its
/// expected share. The hit gate's judge pins the same draws and intended times for these seeds
/// and this rate, including when `seed + i` wraps past 2^64.
#[test]
fn the_schedule_draws_records_by_the_workload_weights() {
    for workload in &WORKLOADS {
        let plan = Plan::checked(workload.name, 1_000, 4_000, 7, "none".into()).unwrap();
        let mut counts = [0u64; RECORDS.len()];
        for i in 0..plan.requests {
            counts[plan.record(i)] += 1;
        }
        for (n, &count) in counts.iter().enumerate() {
            let share = workload.weights[n] * plan.requests / workload.weights.iter().sum::<u64>();
            assert!(
                (share == 0 && count == 0) || (count * 4 > share * 3 && count * 4 < share * 5),
                "{} record {n}: {count} draws for a share of {share}",
                workload.name
            );
        }
    }
    let draws = |seed: u64| {
        let plan = Plan::checked("request-weighted", 3, 12, seed, "none".into()).unwrap();
        (0..12).map(|i| plan.record(i)).collect::<Vec<_>>()
    };
    assert_eq!(draws(7), [3, 2, 0, 2, 1, 3, 3, 2, 1, 3, 3, 2]);
    assert_eq!(draws(u64::MAX - 4), [2, 2, 1, 1, 0, 3, 1, 2, 1, 2, 2, 0]);
    let plan = Plan::checked("request-weighted", 3, 5, 7, "none".into()).unwrap();
    assert_eq!(
        (0..5).map(|i| plan.intended_us(0, i)).collect::<Vec<_>>(),
        [0, 333_333, 666_666, 1_000_000, 1_333_333],
        "intended times at 3 per second floor each interval"
    );
}

/// The plan refuses every value the judge cannot bind before any device work.
#[test]
fn the_plan_refuses_values_the_judge_cannot_bind() {
    let plan = |workload: &str, rate, requests, previous: &str| {
        Plan::checked(workload, rate, requests, 1, previous.into()).map(drop)
    };
    assert_eq!(plan("request-weighted", 1_000, 10, "none"), Ok(()));
    assert_eq!(
        plan("large-object", MAX_RATE, MAX_REQUESTS, &"ab".repeat(32)),
        Ok(())
    );
    for (workload, rate, requests, previous) in [
        ("small-object", 1_000, 10, "none"),
        ("request-weighted", 0, 10, "none"),
        ("request-weighted", MAX_RATE + 1, 10, "none"),
        ("request-weighted", 1_000, 0, "none"),
        ("request-weighted", 1_000, MAX_REQUESTS + 1, "none"),
        ("request-weighted", 1_000, 10, "NONE"),
        ("request-weighted", 1_000, 10, &"AB".repeat(32)),
        ("request-weighted", 1_000, 10, &"ab".repeat(31)),
    ] {
        assert!(
            plan(workload, rate, requests, previous).is_err(),
            "{workload} {rate} {requests} {previous}"
        );
    }
}

/// Every client outcome maps to the stratum name the judge reads.
#[test]
fn every_outcome_maps_to_the_judges_stratum_name() {
    for (outcome, name) in [
        (Outcome::Complete, "hit"),
        (Outcome::Missing, "miss"),
        (Outcome::Pressure(Status::RequestPressure), "refused"),
        (Outcome::Failed(Status::TimedOut), "error"),
        (Outcome::Incomplete(Status::OwnerUnavailable), "error"),
    ] {
        assert_eq!(Stratum::of(outcome).name(), name, "{outcome:?}");
    }
}

/// The samples file is created only where no entry exists: a second creation, a live link and
/// a dangling link at the path are refused, and neither link's target is written or created.
/// A directory another user can write is refused before the file is created.
#[test]
fn the_samples_file_is_created_new_and_never_through_a_link() {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "hit-gate-samples", 0o777);
    let path = dir.join("run.samples");
    drop(create_samples(&path).expect("a new path is created"));
    assert!(
        create_samples(&path).is_err(),
        "an existing file is refused"
    );
    let (target, live, dangling) = (
        dir.join("target"),
        dir.join("live.samples"),
        dir.join("dangling.samples"),
    );
    std::fs::write(&target, "kept").unwrap();
    std::os::unix::fs::symlink(&target, &live).unwrap();
    std::os::unix::fs::symlink(dir.join("absent"), &dangling).unwrap();
    assert!(create_samples(&live).is_err(), "a live link is refused");
    assert!(
        create_samples(&dangling).is_err(),
        "a dangling link is refused"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "kept");
    assert!(
        !dir.join("absent").exists(),
        "no file appears at a link's target"
    );
    let shared = dir.join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::set_permissions(&shared, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
    assert_eq!(
        private_parent(&shared.join("run.samples")),
        Err(shared),
        "a directory others can write is refused at that directory"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The cell's workloads are the manifest's: `qualification.workloads` in
/// `scripts/hardware-profiles.json` names each workload with these records and weights, which
/// the judge compares with every samples header.
#[test]
fn the_manifest_declares_the_cells_workloads() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/hardware-profiles.json"
    );
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let declared = manifest["qualification"]["workloads"]
        .as_object()
        .expect("the manifest declares workloads");
    assert_eq!(declared.len(), WORKLOADS.len());
    for workload in &WORKLOADS {
        let entry = &declared[workload.name];
        assert_eq!(
            entry["records"],
            serde_json::json!(RECORDS),
            "{}",
            workload.name
        );
        assert_eq!(
            entry["weights"],
            serde_json::json!(workload.weights),
            "{}",
            workload.name
        );
    }
}

/// Runs `requests` GETs of `workload` at 1,000,000 per second over a simulated owner that
/// published `published`, each `(n, bytes)` stored under record `n`'s key and metadata length,
/// and returns the run's start, its plan and its samples.
fn simulated_run(
    published: &[(usize, Vec<u8>)],
    workload: &'static Workload,
    requests: u64,
) -> (u64, Plan, Vec<Sample>) {
    let storage = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let (receive, client_pool) = (pool(), pool());
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let objects: Vec<_> = published
        .iter()
        .map(|(n, bytes)| (key(*n as u8 + 1), RECORDS[*n].1, bytes.as_slice()))
        .collect();
    let (client_end, owner_end, net) = network(64, 8384, SESSION, [Faults::default(); 2]);
    crate::net::arm22::ACTOR.set(1);
    let (mut owner, control) = start(&storage, &buffers, &receive, &objects, vec![owner_end]);
    crate::net::arm22::ACTOR.set(0);
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net,
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut client = client(
        0,
        &client_pool,
        &releases,
        Box::default(),
        client_end,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the session opened");
    let plan = Plan::checked(workload.name, 1_000_000, requests, 3, "none".into()).unwrap();
    let start_us = Pump::<LinkEnd<'_>>::now_us(&pump);
    let mut samples = Vec::new();
    open_loop(&mut client, &mut pump, &plan, SIM_WAIT_US, &mut samples);
    (start_us, plan, samples)
}

/// Over the simulated owner, 24 GETs intended at once queue behind the client's two request
/// slots: every GET yields one hit sample with its exact record, samples keep their intended
/// send, so a GET admitted late counts its wait, each sample ends one turn after the client's
/// own decision time, the end of the deciding turn, and the samples file holds the header the
/// hit gate's judge reads and one line per GET.
#[test]
fn an_open_loop_run_records_each_get_from_its_intended_send_over_the_simulated_owner() {
    let published: Vec<_> = (0..RECORDS.len()).map(|n| (n, record(n))).collect();
    let (start_us, plan, samples) = simulated_run(&published, &WORKLOADS[0], 24);
    assert_eq!(samples.len(), 24, "one sample per GET");
    for (i, sample) in samples.iter().enumerate() {
        assert_eq!(sample.intended_us, plan.intended_us(start_us, i as u64));
        assert_eq!(sample.record, plan.record(i as u64));
        assert_eq!(sample.stratum, Stratum::Hit, "GET {i}");
        assert!(
            sample.intended_us <= sample.attempted_us
                && sample.attempted_us <= sample.admitted_us
                && sample.admitted_us < sample.end_us
        );
        assert!(
            sample.attempted_us <= sample.intended_us + TURN_US,
            "GET {i} is first attempted on the pass after its intended send, whatever it waits for"
        );
        assert_eq!(
            sample.end_us,
            sample.decided_us + TURN_US,
            "GET {i} ends at the end of the turn whose poll decided it"
        );
    }
    let lagged = samples
        .iter()
        .filter(|sample| sample.admitted_us > sample.intended_us + TURN_US)
        .count();
    assert!(
        lagged > 0,
        "GETs beyond the two request slots wait, and their wait counts from the intended send"
    );
    let mut bytes = Vec::new();
    let digest = plan.write_samples(&mut bytes, &samples).unwrap();
    assert_eq!(
        digest,
        hex(&Sha256::digest(&bytes)),
        "the digest is the file's"
    );
    let text = String::from_utf8(bytes).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 25);
    let header: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    let mut keys: Vec<_> = header.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "previous",
            "rate",
            "records",
            "requests",
            "seed",
            "slots",
            "source",
            "started_unix_ms",
            "weights",
            "workload"
        ],
        "the sorted keys of the samples header the hit gate's judge reads"
    );
    assert_eq!(header["workload"], "request-weighted");
    assert_eq!(header["slots"], SLOTS);
    assert_eq!(header["previous"], "none");
    let first: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(
        first,
        serde_json::json!([
            samples[0].intended_us,
            samples[0].attempted_us,
            samples[0].admitted_us,
            samples[0].end_us,
            samples[0].record,
            "hit",
            SOURCE
        ])
    );
}

/// A GET of a record the owner never published is a miss sample, never a hit.
#[test]
fn a_get_of_an_unpublished_record_is_a_miss_sample() {
    let published: Vec<_> = [0, 1, 3].into_iter().map(|n| (n, record(n))).collect();
    let (_, _, samples) = simulated_run(&published, &WORKLOADS[1], 4);
    assert_eq!(samples.len(), 4);
    assert!(
        samples
            .iter()
            .all(|sample| sample.record == 2 && sample.stratum == Stratum::Miss),
        "{samples:?}"
    );
}

/// CONTROL: an owner that publishes other bytes under record 2's key passes the client's own
/// checks, and the cell's comparison with the record it generates fails the run.
#[test]
#[should_panic(expected = "a hit's bytes are its record")]
fn control_a_hit_with_other_bytes_than_its_record_fails_the_cell() {
    let mut other = record(2);
    let last = other.len() - 1;
    other[last] ^= 1;
    simulated_run(&[(2, other)], &WORKLOADS[1], 2);
}

// Research case of bet 13 of the outside seat outside-explore-hit-ns; appended to
// crates/kestrike/src/net/host_pair_tests/hit_gate.rs of a research tree.

/// The research workloads: the four records at equal weight, the 8,192-byte record alone, the 241,011-byte
/// record alone, the 15,743-byte record alone, the 8,076-byte record alone.
static PAIRPROF_WORKLOADS: [Workload; 5] = [
    Workload {
        name: "request-weighted",
        weights: [1, 1, 1, 1],
    },
    Workload {
        name: "small",
        weights: [1, 0, 0, 0],
    },
    Workload {
        name: "large-object",
        weights: [0, 0, 1, 0],
    },
    Workload {
        name: "middle",
        weights: [0, 1, 0, 0],
    },
    Workload {
        name: "one-fragment",
        weights: [0, 0, 0, 1],
    },
];

/// GETs over the simulated owner, timed: `PAIRPROF_PASSES` passes of `PAIRPROF_REQUESTS` GETs of workload
/// `PAIRPROF_WORKLOAD` at `PAIRPROF_RATE` GETs a simulated second for each arm of `PAIRPROF_ARMS`
/// (`NAME:NETCOLD:SWITCHES`, comma separated), the arms in turn inside each pass. `SWITCHES` is the arm's word of
/// `arm13` switches. The owner's and the client's polls are timed apart by the processor's counter.
#[test]
#[ignore = "a research profile, run by name"]
fn pairprof13() {
    pairprof13_loop();
}

/// The loop of `pairprof13`, which the research target `lean_pair` runs from its `main`.
pub(crate) fn pairprof13_loop() {
    use crate::net::{arm8, arm13, arm22};
    let var = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    };
    let ticks = |clock| {
        let mut spec = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `spec` is a live, writable `timespec`, which `clock_gettime` alone writes.
        assert_eq!(unsafe { libc::clock_gettime(clock, &mut spec) }, 0);
        spec.tv_sec as u64 * 1_000_000_000 + spec.tv_nsec as u64
    };
    let requests = var("PAIRPROF_REQUESTS", 20_000);
    crate::net::arm23::AHEAD.set(var("PAIRPROF_AHEAD", 0) as usize);
    let passes = var("PAIRPROF_PASSES", 3);
    let rate = var("PAIRPROF_RATE", 1_000_000);
    let workload: &'static Workload = match std::env::var("PAIRPROF_WEIGHTS") {
        Ok(text) => {
            let weights: Vec<u64> = text
                .split(',')
                .map(|weight| weight.parse().expect("a weight"))
                .collect();
            Box::leak(Box::new(Workload {
                name: "weights",
                weights: weights.try_into().expect("four weights"),
            }))
        }
        Err(_) => &PAIRPROF_WORKLOADS[var("PAIRPROF_WORKLOAD", 0) as usize],
    };
    crate::net::arm26::from_env();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let arms = std::env::var("PAIRPROF_ARMS").unwrap_or_else(|_| "tree:0:0".to_owned());
    let arms: Vec<(String, bool, u64)> = arms
        .split(',')
        .map(|text| {
            let parts: Vec<&str> = text.split(':').collect();
            (
                parts[0].to_owned(),
                parts[1] == "1",
                parts[2].parse().expect("a word of switches"),
            )
        })
        .collect();
    let published: Vec<_> = (0..RECORDS.len()).map(|n| (n, record(n))).collect();

    let storage = crate::net::arm72::successor(heap_storage_on(SIM_PAYLOAD, BODY_CAP));
    {
        // SAFETY: `storage` stands in this frame until the function returns, and `clear_ahead` drops the closure before that.
        let origin: &'static crate::storage::Storage<TestPlatform> = unsafe { &*std::ptr::from_ref(&storage) };
        crate::net::arm71::set_classifier(Box::new(move |key: &[u8; 32]| origin.outside71(key)));
        let mut reader = None;
        crate::net::arm70::set_ahead(Box::new(move |key: &[u8; 32]| match crate::net::arm70::conf().ahead {
            1 => origin.hint_lookup(key),
            2 => {
                let reader = reader.get_or_insert_with(|| origin.register().expect("a registration"));
                drop(reader.lookup(key, 2, &mut crate::storage::WorkBudget::new(1024)));
            }
            3 => origin.hint_hit70(key),
            _ => {}
        }));
    }
    let shape36 = crate::net::arm36::shape();
    let buffers = if shape36.set {
        crate::storage::volume_fixture::pools_with(
            TestPlatform::heap(4096),
            (16, shape36.buffer),
            (9, shape36.buffer),
            crate::storage::owner_fixture::HARDWARE_UNIT,
            0,
        )
    } else {
        arena_on(TestPlatform::heap(4096), 16, 8)
    };
    println!(
        "PAIRPROF36 shape {shape36:?} window={} batch={}",
        crate::net::arm36::window(),
        crate::net::arm36::batch()
    );
    let pool36 = || {
        let window = crate::net::arm36::window();
        let batch = crate::net::arm36::batch();
        if window == 4 && batch == 8 && crate::net::arm71::group() <= 4 {
            pool()
        } else {
            crate::net::packet::test_pool(crate::net::arm71::slots(4) * window + 16 + batch, batch).unwrap()
        }
    };
    let (receive, client_pool) = (pool36(), pool36());
    let releases = Releases::new(crate::net::arm71::slots(4), &mut EngineBudget::new(1 << 20)).unwrap();
    let mut objects: Vec<_> = published
        .iter()
        .map(|(n, bytes)| (key(*n as u8 + 1), RECORDS[*n].1, bytes.as_slice()))
        .collect();
    objects.extend((0..crate::net::arm70::keys()).map(|index| (crate::net::arm70::key(index), RECORDS[0].1, published[0].1.as_slice())));
    println!("PAIRPROF70 conf {:?} objects={}", crate::net::arm70::conf(), objects.len());
    let record_path = std::env::var("PAIRPROF_RECORD").ok();
    if record_path.is_some() {
        arm22::MODE.set(arm22::RECORD);
        crate::net::arm23::FULL.set(std::env::var("PAIRPROF_RECORD_FULL").is_ok_and(|value| value == "1"));
    }
    dose22();
    let (client_end, owner_end, net) = network(64, 8384, SESSION, [Faults::default(); 2]);
    crate::net::arm22::ACTOR.set(1);
    let (mut owner, control) = if crate::net::arm72::mode() != 0 {
        let media72 = crate::storage::volume_fixture::media72();
        let entries = {
            let first = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
            let first_buffers = arena_on(TestPlatform::heap(4096), 16, 8);
            crate::net::owner_tests::fill72(&first, &first_buffers, &objects, &media72)
        };
        crate::net::owner_tests::start72(&storage, &buffers, &receive, vec![owner_end], &media72, (&entries, &objects))
    } else if crate::net::arm36::departs() {
        crate::net::owner_tests::start36(&storage, &buffers, &receive, &objects, vec![owner_end], shape36)
    } else {
        start(&storage, &buffers, &receive, &objects, vec![owner_end])
    };
    crate::net::arm22::ACTOR.set(0);
    crate::net::arm71::classify_all();
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net: Rc::clone(&net),
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    if crate::net::arm23::FULL.get() {
        arm22::mark(crate::net::arm23::DRAWS, 0, arm22::draws(0) as u32);
    }
    let mut client = client(
        0,
        &client_pool,
        &releases,
        Box::default(),
        client_end,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the session opened");

    for round in 0..passes * arms.len() as u64 {
        let pass = round / arms.len() as u64;
        // The arms' order turns by one each pass, so no arm always runs behind the same arm.
        let (arm, netcold, switches) = arms[((round + pass) % arms.len() as u64) as usize].clone();
        arm8::NETCOLD.set(netcold);
        arm13::SWITCHES.set(switches);
        arm8::reset();
        arm13::reset();
        crate::net::arm24::reset();
        crate::net::arm27::reset();
        crate::net::arm23::reset();
        crate::net::arm26::reset(pass + 1);
        crate::net::arm29::reset();
        crate::net::arm70::reset();
        arm22::DOSE_TICKS.set(0);
        let plan = Plan {
            workload,
            rate,
            requests,
            seed: 3 + pass,
            previous: "none".into(),
            started_unix_ms: 0,
        };
        arm22::event(arm22::PASS_START, pump.turn, pass as u32);
        if pass + 1 == passes {
            crate::net::arm36::trace_from_env();
        }
        crate::net::arm36::READS0.set(pump.control.accepted(crate::storage::Operation::Read) as u64);
        crate::net::arm36::RECEIVED0.set(pump.owner.report().received);
        crate::net::arm36::SENT0.set(pump.owner.report().sent);
        let turn0 = pump.turn;
        let mut samples = Vec::with_capacity(requests as usize);
        let from = (
            ticks(libc::CLOCK_MONOTONIC),
            ticks(libc::CLOCK_THREAD_CPUTIME_ID),
        );
        crate::net::arm46::pass_start();
        open_loop(&mut client, &mut pump, &plan, SIM_WAIT_US, &mut samples);
        let spent = (
            ticks(libc::CLOCK_MONOTONIC) - from.0,
            ticks(libc::CLOCK_THREAD_CPUTIME_ID) - from.1,
        );
        arm22::event(arm22::PASS_END, pump.turn, samples.len() as u32);
        let hits = samples
            .iter()
            .filter(|sample| sample.stratum == Stratum::Hit)
            .count();
        let bytes: usize = samples.iter().map(|sample| RECORDS[sample.record].0).sum();
        let gets = samples.len() as f64;
        let decide_us: u64 = samples
            .iter()
            .map(|sample| sample.decided_us - sample.admitted_us)
            .sum();
        let link = arm8::NET_FLUSH_NS.get() + arm8::NET_COPY_NS.get();
        println!(
            "PAIRPROF13 arm={arm} pass={pass} workload={} rate={rate} requests={} hits={hits} body_bytes={bytes} cpu_ns_per_get={:.1} lean_ns_per_get={:.1} owner_ns_per_get={:.1} owner_polls_per_get={:.4} client_ns_per_get={:.1} client_polls_per_get={:.4} link_copy_ns_per_get={:.1} link_flush_ns_per_get={:.1} turns_per_get={:.4} decide_us_per_get={:.3} dose_ns_per_get={:.1} api_ns_per_get={:.1} api_calls_per_get={:.2} owner_sent={} owner_sent_bytes={} wall_ns={}",
            workload.name,
            samples.len(),
            spent.1 as f64 / gets,
            spent.1.saturating_sub(link) as f64 / gets,
            arm13::OWNER_TICKS.get() as f64 / gets,
            arm13::OWNER_POLLS.get() as f64 / gets,
            arm13::CLIENT_TICKS.get() as f64 / gets,
            arm13::CLIENT_POLLS.get() as f64 / gets,
            arm8::NET_COPY_NS.get() as f64 / gets,
            arm8::NET_FLUSH_NS.get() as f64 / gets,
            (pump.turn - turn0) as f64 / gets,
            decide_us as f64 / gets,
            arm22::DOSE_TICKS.get() as f64 / gets,
            crate::net::arm23::API_TICKS.get() as f64 / gets,
            crate::net::arm23::API_CALLS.get() as f64 / gets,
            arm22::SENT.get(),
            arm22::SENT_BYTES.get(),
            spent.0,
        );
        println!(
            "PAIRPROF40 arm={arm} pass={pass} flush_client_ns_per_get={:.1} flush_owner_ns_per_get={:.1} flushed_client_per_get={:.4} flushed_owner_per_get={:.4} copy_client_ns_per_get={:.1} copy_owner_ns_per_get={:.1}",
            arm8::NET_FLUSH_SIDE.with(|sides| sides[0].get()) as f64 / gets,
            arm8::NET_FLUSH_SIDE.with(|sides| sides[1].get()) as f64 / gets,
            arm8::NET_FLUSH_SIDE.with(|sides| sides[2].get()) as f64 / gets,
            arm8::NET_FLUSH_SIDE.with(|sides| sides[3].get()) as f64 / gets,
            arm8::NET_FLUSH_SIDE.with(|sides| sides[4].get()) as f64 / gets,
            arm8::NET_FLUSH_SIDE.with(|sides| sides[5].get()) as f64 / gets,
        );
        println!("PAIRPROF43 pass={pass} {}", crate::net::arm43::take());
        println!("PAIRPROF44 pass={pass} {}", crate::net::arm44::take());
        println!("PAIRPROF45 pass={pass} {}", crate::net::arm45::take());
        println!("PAIRPROF46 arm={arm} pass={pass} {} {}", crate::net::arm46::take(gets), crate::net::arm46::clocked(gets));
        println!("PAIRPROF22 curve pass={pass} {}", arm22::curve());
        println!(
            "PAIRPROF36 arm={arm} pass={pass} reads_per_get={:.4} owner_received_per_get={:.4} owner_sent_per_get={:.4}",
            (pump.control.accepted(crate::storage::Operation::Read) as u64 - crate::net::arm36::READS0.get()) as f64 / gets,
            (pump.owner.report().received - crate::net::arm36::RECEIVED0.get()) as f64 / gets,
            (pump.owner.report().sent - crate::net::arm36::SENT0.get()) as f64 / gets,
        );
        crate::net::arm24::report(pass);
        crate::net::arm27::report(&arm, pass);
        crate::net::arm29::report(&arm, pass);
        crate::net::arm70::report(&arm, pass);
        crate::net::arm71::report(
            &arm,
            pass,
            pump.owner.report().get_frames,
            pump.owner.report().get_datagrams,
            crate::net::owner::WINDOW_TAGS.get() as u64,
        );
        crate::net::arm71::report_places(&arm, pass, pump.owner.windows().prepared, pump.owner.windows().gets);
        println!(
            "PAIRPROF29M arm={arm} pass={pass} maintained={} refused={} contended={}",
            pump.owner.report().maintained,
            pump.owner.report().maintenance_refused,
            pump.owner.report().maintenance_contended
        );
        let mut gets = [0_u64; RECORDS.len()];
        samples.iter().for_each(|sample| gets[sample.record] += 1);
        crate::net::arm26::report(&arm, pass, &gets);
        assert_eq!(hits, samples.len(), "every GET of the pass is a hit");
    }
    crate::net::arm70::clear_ahead();
    if let Some(path) = record_path {
        std::fs::write(&path, arm22::take()).expect("the record's file");
    }
    arm8::NETCOLD.set(false);
    arm13::SWITCHES.set(0);
    arm8::reset();
    arm13::reset();
    crate::net::arm24::reset();
    crate::net::arm27::reset();
}

// Research case of bet 22 of the outside seat outside-explore-hit-ns: the replay of a recorded pair into an
// owner with no client.

/// Sets the doses of `PAIRPROF_DOSE=CODE:BRANCH:DATA[:TAKEN[:COND[:EVERY]]]`, each sled and the data in KiB,
/// `EVERY` the count of owner polls from one dose to the next.
fn dose22() {
    let text = std::env::var("PAIRPROF_DOSE").unwrap_or_else(|_| "0:0:0".to_owned());
    let parts: Vec<usize> = text
        .split(':')
        .map(|part| part.parse::<usize>().expect("a dose in KiB") << 10)
        .collect();
    crate::net::arm22::set_dose(&parts);
    if parts.get(7).copied().unwrap_or(0) != 0 {
        crate::net::arm22::set_world(world22);
    }
}

/// Plays the record at `path` into an owner over the simulated disk and link, with no client: the client's
/// datagrams enter the link at their recorded turns and a stub takes the owner's datagrams off the link at the
/// turns the client took them. `PAIRPROF_VERIFY=1` compares every datagram the owner sends with the record.
/// `PAIRPROF_BARE=1` runs each turn with no controller round and no observation of the owner.
pub(crate) fn pairprof22_replay(path: &str) {
    use crate::net::arm13::{OWNER_POLLS, OWNER_TICKS, polled};
    use crate::net::datagram::Received;
    use crate::net::{arm8, arm13, arm22};
    let var = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    };
    let ticks = |clock| {
        let mut spec = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `spec` is a live, writable `timespec`, which `clock_gettime` alone writes.
        assert_eq!(unsafe { libc::clock_gettime(clock, &mut spec) }, 0);
        spec.tv_sec as u64 * 1_000_000_000 + spec.tv_nsec as u64
    };
    let bare = var("PAIRPROF_BARE", 0) == 1;
    let verify = var("PAIRPROF_VERIFY", 0) == 1;
    let arm = match (bare, verify) {
        (_, true) => "verify",
        (true, false) => "bare",
        (false, false) => "alone",
    };
    let published: Vec<_> = (0..RECORDS.len()).map(|n| (n, record(n))).collect();
    let storage = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let (receive, client_pool) = (pool(), pool());
    let objects: Vec<_> = published
        .iter()
        .map(|(n, bytes)| (key(*n as u8 + 1), RECORDS[*n].1, bytes.as_slice()))
        .collect();
    arm22::load(std::fs::read(path).expect("the record's file"));
    arm22::MODE.set(if verify { arm22::VERIFY } else { arm22::REPLAY });
    dose22();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let (mut client_end, owner_end, net) = network(64, 8384, SESSION, [Faults::default(); 2]);
    crate::net::arm22::ACTOR.set(1);
    let (mut owner, control) = start(&storage, &buffers, &receive, &objects, vec![owner_end]);
    crate::net::arm22::ACTOR.set(0);
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net: Rc::clone(&net),
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    neighbour22(&objects);
    let mut into: Vec<Option<crate::net::packet::PacketLease<'_>>> = (0..64).map(|_| None).collect();
    let mut meta: Vec<Received> = (0..64)
        .map(|_| Received {
            peer: None,
            truncated: false,
        })
        .collect();
    let (mut from, mut pass, mut turn0) = ((0_u64, 0_u64), 0_u32, 0_u64);
    let (mut unexpected, mut short) = (0_u64, 0_u64);
    let side_net = Rc::clone(&net);
    let mut side = |turn: u64| {
        while let Some((kind, at, value)) = arm22::peek() {
            if kind == arm22::TO_CLIENT {
                if at >= turn {
                    break;
                }
                // A datagram of an earlier turn that the owner's poll left in the record.
                if verify {
                    unexpected += 1;
                }
                arm22::skip(kind, value);
                continue;
            }
            if at > turn {
                break;
            }
            match kind {
                arm22::TO_OWNER => {
                    arm22::with_body(value, |bytes| side_net.borrow_mut().inject22(1, bytes));
                }
                arm22::DELIVERED => {
                    let got = client_end
                        .receive(&client_pool, &mut into[..1], &mut meta[..1])
                        .expect("the stub's receive");
                    short += u64::from(got != 1);
                    into[0] = None;
                }
                arm22::CLEARED => side_net.borrow_mut().clear(CLIENT_SIDE),
                arm22::PASS_START => {
                    arm8::reset();
                    arm13::reset();
                    crate::net::arm24::reset();
                    crate::net::arm27::reset();
                    arm22::DOSE_TICKS.set(0);
                    pass = value;
                    turn0 = turn;
                    from = (
                        ticks(libc::CLOCK_MONOTONIC),
                        ticks(libc::CLOCK_THREAD_CPUTIME_ID),
                    );
                }
                arm22::PASS_END => {
                    let spent = (
                        ticks(libc::CLOCK_MONOTONIC) - from.0,
                        ticks(libc::CLOCK_THREAD_CPUTIME_ID) - from.1,
                    );
                    let gets = f64::from(value);
                    let link = arm8::NET_FLUSH_NS.get() + arm8::NET_COPY_NS.get();
                    println!(
                        "PAIRPROF13 arm={arm} pass={pass} requests={value} cpu_ns_per_get={:.1} lean_ns_per_get={:.1} owner_ns_per_get={:.1} owner_polls_per_get={:.4} client_ns_per_get=0.0 client_polls_per_get=0.0000 link_copy_ns_per_get={:.1} turns_per_get={:.4} dose_ns_per_get={:.1} owner_sent={} owner_sent_bytes={} matched={} mismatched={} unexpected={unexpected} short={short} wall_ns={}",
                        spent.1 as f64 / gets,
                        spent.1.saturating_sub(link) as f64 / gets,
                        arm13::OWNER_TICKS.get() as f64 / gets,
                        arm13::OWNER_POLLS.get() as f64 / gets,
                        arm8::NET_COPY_NS.get() as f64 / gets,
                        (turn - turn0) as f64 / gets,
                        arm22::DOSE_TICKS.get() as f64 / gets,
                        arm22::SENT.get(),
                        arm22::SENT_BYTES.get(),
                        arm22::MATCHED.get(),
                        arm22::MISMATCHED.get(),
                        spent.0,
                    );
                    println!("PAIRPROF43 pass={pass} {}", crate::net::arm43::take());
                    println!("PAIRPROF44 pass={pass} {}", crate::net::arm44::take());
                    println!("PAIRPROF45 pass={pass} {}", crate::net::arm45::take());
                    println!("PAIRPROF22 curve pass={pass} {}", arm22::curve());
                    crate::net::arm24::report(u64::from(pass));
                    crate::net::arm27::report(arm, u64::from(pass));
                }
                other => panic!("an event of kind {other} in the record"),
            }
            arm22::skip(kind, value);
        }
    };
    while arm22::peek().is_some() {
        let turn = pump.turn;
        if bare {
            net.borrow_mut().advance(turn);
            side(turn);
            pump.control.tick(64);
            let before22 = OWNER_TICKS.get();
            arm22::pollute();
            crate::net::arm27::ahead();
            arm22::ACTOR.set(1);
            let begun = arm8::ticks();
            pump.owner.poll(turn * TURN_US);
            polled(&OWNER_TICKS, &OWNER_POLLS, begun);
            arm22::polled(OWNER_TICKS.get() - before22);
            arm22::ACTOR.set(0);
            pump.turn += 1;
        } else {
            pump.owner_turn(Actor::Client(0), || side(turn));
        }
    }
    let report = pump.owner.report();
    println!("PAIRPROF22 end arm={arm} turns={} owner_received={}", pump.turn, report.received);
    arm22::MODE.set(arm22::OFF);
}

/// Real work of the tree for a dose: a second volume formatted on fresh storage, the four records published to
/// it, and a second owner started over it and dropped.
fn world22() {
    let published: Vec<_> = (0..RECORDS.len()).map(|n| (n, record(n))).collect();
    let storage = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let receive = pool();
    let objects: Vec<_> = published
        .iter()
        .map(|(n, bytes)| (key(*n as u8 + 1), RECORDS[*n].1, bytes.as_slice()))
        .collect();
    let (client_end, owner_end, _net) = network(64, 8384, SESSION, [Faults::default(); 2]);
    let (owner, control) = start(&storage, &buffers, &receive, &objects, vec![owner_end]);
    std::hint::black_box((&owner, &control, &client_end));
}

/// A second world for the doses of `PAIRPROF_NEIGHBOUR=KIND:COUNT`: its own storage, link, owner and client,
/// kept for the process's life, which run `COUNT` requests of `KIND` at each dose: `miss` (a GET of a key
/// nobody published), `small` (a GET of the 8,192-byte record) or `large` (a GET of the 241,011-byte record).
fn neighbour22(objects: &[([u8; 32], usize, &[u8])]) {
    use crate::net::{arm8, arm13, arm22};
    let Ok(text) = std::env::var("PAIRPROF_NEIGHBOUR") else {
        return;
    };
    let (kind, count) = text.split_once(':').expect("KIND:COUNT");
    let count: usize = count.parse().expect("a count");
    let kind = kind.to_owned();
    let wait_us = std::env::var("PAIRPROF_NEIGHBOUR_WAIT")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(SIM_WAIT_US);
    let (mode, sent) = (arm22::MODE.replace(arm22::OFF), (arm22::SENT.get(), arm22::SENT_BYTES.get()));
    let storage: &'static _ = Box::leak(Box::new(heap_storage_on(SIM_PAYLOAD, BODY_CAP)));
    let buffers: &'static _ = Box::leak(Box::new(arena_on(TestPlatform::heap(4096), 16, 8)));
    let receive: &'static PacketPool<'static> = Box::leak(Box::new(pool()));
    let client_pool: &'static PacketPool<'static> = Box::leak(Box::new(pool()));
    let releases: &'static Releases =
        Box::leak(Box::new(Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap()));
    let (client_end, owner_end, net) = network(64, 8384, SESSION, [Faults::default(); 2]);
    let (owner, control) = start(storage, buffers, receive, objects, vec![owner_end]);
    let owner = Box::leak(Box::new(owner));
    let control: &'static SimControl = Box::leak(Box::new(control));
    let mut pump = Simulated {
        owner,
        control,
        net,
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut client = client(
        0,
        client_pool,
        releases,
        Box::default(),
        client_end,
        &mut pump,
    )
    .map_err(|_| "no session")
    .expect("the neighbour's session opened");
    arm22::MODE.set(mode);
    arm22::SENT.set(sent.0);
    arm22::SENT_BYTES.set(sent.1);
    arm22::set_neighbour(Box::new(move || {
        let kept = (
            arm13::OWNER_TICKS.get(),
            arm13::OWNER_POLLS.get(),
            arm13::CLIENT_TICKS.get(),
            arm13::CLIENT_POLLS.get(),
            arm8::NET_COPY_NS.get(),
            arm22::SENT.get(),
            arm22::SENT_BYTES.get(),
        );
        for _ in 0..count {
            let now = pump.turn * TURN_US;
            let id = match kind.as_str() {
                "miss" => client.get(key(200), 64, BODY_CAP as u32, now, wait_us),
                "small" => get(&mut client, 0, now, wait_us),
                "large" => get(&mut client, 2, now, wait_us),
                other => panic!("a neighbour of kind {other}"),
            }
            .expect("a request slot");
            let fetched = fetch(&mut client, id, &mut pump);
            std::hint::black_box(fetched.outcome);
        }
        arm13::OWNER_TICKS.set(kept.0);
        arm13::OWNER_POLLS.set(kept.1);
        arm13::CLIENT_TICKS.set(kept.2);
        arm13::CLIENT_POLLS.set(kept.3);
        arm8::NET_COPY_NS.set(kept.4);
        arm22::SENT.set(kept.5);
        arm22::SENT_BYTES.set(kept.6);
    }));
}
struct Stub23<'n> {
    net: Rc<RefCell<Net<'n>>>,
    end: LinkEnd<'n>,
    pool: &'n PacketPool<'n>,
}

impl Stub23<'_> {
    /// Takes every datagram the client sent off the link.
    fn take(&mut self) {
        loop {
            let mut into: [Option<crate::net::packet::PacketLease<'_>>; 16] = [const { None }; 16];
            let mut meta = [crate::net::datagram::Received::default(); 16];
            let got = self
                .end
                .receive(self.pool, &mut into, &mut meta)
                .expect("the stub's receive");
            if got == 0 {
                break;
            }
        }
    }
}

/// The pump of the client alone: each turn polls the client and then queues the datagrams the recorded owner
/// sent in that turn.
struct Replay23<'n> {
    turn: u64,
    stub: Option<Stub23<'n>>,
    rounds: bool,
}

impl<'m, D: Datagrams<'m> + crate::net::arm23::Staging> Pump<'m, D> for Replay23<'m> {
    fn now_us(&self) -> u64 {
        self.turn * TURN_US
    }

    fn turn(&mut self, client: &mut Client<'m, D>) {
        use crate::net::arm13::{CLIENT_POLLS, CLIENT_TICKS, polled};
        use crate::net::{arm8, arm22, arm23};
        use crate::net::arm23::Staging as _;
        let turn = self.turn;
        let now = turn * TURN_US;
        arm23::set_turn(turn);
        if crate::net::arm13::on(7) {
            client.transport().hint_staged();
        }
        if crate::net::arm13::on(7) || crate::net::arm13::on(9) {
            let from = arm8::ticks();
            while arm8::ticks() - from < arm23::LEAD.get() {}
        }
        {
        let net = self.stub.as_ref().map(|stub| Rc::clone(&stub.net));
        let mut advance = || {
            if let Some(net) = &net {
                net.borrow_mut().advance(turn);
            }
        };
        let mut poll = || {
            let before = CLIENT_TICKS.get();
            arm22::pollute();
            crate::net::arm27::ahead();
            let from = arm8::ticks();
            let _ = client.poll(now);
            polled(&CLIENT_TICKS, &CLIENT_POLLS, from);
            arm22::polled(CLIENT_TICKS.get() - before);
        };
        let stub = &mut self.stub;
        let mut tail = || {
            if let Some(stub) = stub.as_mut() {
                stub.take();
            }
            arm23::end_turn(turn);
            if let Some(stub) = stub.as_mut() {
                arm23::drain(|bytes| stub.net.borrow_mut().inject22(0, bytes));
            }
        };
        if self.rounds {
            round(&mut [
                Act::new(Actor::Link(0), &mut advance),
                Act::new(Actor::Client(0), &mut poll),
                Act::new(Actor::Disk(0), &mut || {}),
                Act::new(Actor::Owner(0), &mut tail),
            ]);
        } else {
            advance();
            poll();
            tail();
        }
        }
        client.transport().stage();
        self.turn += 1;
    }

    fn idle(&mut self, _quiet_us: u64) {
        panic!("the client alone runs no idle turn");
    }
}

/// Runs the passes of the pair's loop on a client whose owner is the record.
fn passes23<'m, D: Datagrams<'m> + crate::net::arm23::Staging>(
    arm: &str,
    client: &mut Client<'m, D>,
    pump: &mut Replay23<'m>,
) {
    use crate::net::{arm8, arm13, arm22, arm23};
    let var = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    };
    let ticks = |clock| {
        let mut spec = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes the live timespec alone.
        assert_eq!(unsafe { libc::clock_gettime(clock, &mut spec) }, 0);
        spec.tv_sec as u64 * 1_000_000_000 + spec.tv_nsec as u64
    };
    let requests = var("PAIRPROF_REQUESTS", 20_000);
    let passes = var("PAIRPROF_PASSES", 3);
    let rate = var("PAIRPROF_RATE", 1_000_000);
    let workload = &PAIRPROF_WORKLOADS[var("PAIRPROF_WORKLOAD", 0) as usize];
    let netcold = var("PAIRPROF_NETCOLD", 0) == 1;
    let switches = var("PAIRPROF_SWITCHES", 0);
    arm23::AHEAD.set(var("PAIRPROF_AHEAD", 0) as usize);
    if let Ok(text) = std::env::var("PAIRPROF_FAR") {
        let parts: Vec<usize> = text.split(":").map(|part| part.parse().expect("a count of lines")).collect();
        arm23::FAR_BUDGET.set([parts[0], parts[1], parts[2]]);
    }
    arm23::reset();
    for _ in 0..1_000_000 {
        arm23::api(|| std::hint::black_box(()));
    }
    println!("PAIRPROF23 empty_api_call_ns={:.2}", arm23::API_TICKS.get() as f64 / 1e6);
    for pass in 0..passes {
        arm8::NETCOLD.set(netcold);
        arm13::SWITCHES.set(switches);
        arm8::reset();
        arm13::reset();
        crate::net::arm24::reset();
        crate::net::arm27::reset();
        arm23::reset();
        arm22::DOSE_TICKS.set(0);
        let plan = Plan {
            workload,
            rate,
            requests,
            seed: 3 + pass,
            previous: "none".into(),
            started_unix_ms: 0,
        };
        let turn0 = pump.turn;
        let mut samples = Vec::with_capacity(requests as usize);
        let from = (
            ticks(libc::CLOCK_MONOTONIC),
            ticks(libc::CLOCK_THREAD_CPUTIME_ID),
        );
        open_loop(client, pump, &plan, SIM_WAIT_US, &mut samples);
        let spent = (
            ticks(libc::CLOCK_MONOTONIC) - from.0,
            ticks(libc::CLOCK_THREAD_CPUTIME_ID) - from.1,
        );
        let hits = samples
            .iter()
            .filter(|sample| sample.stratum == Stratum::Hit)
            .count();
        let bytes: usize = samples.iter().map(|sample| RECORDS[sample.record].0).sum();
        let gets = samples.len() as f64;
        println!(
            "PAIRPROF13 arm={arm} pass={pass} workload={} requests={} hits={hits} body_bytes={bytes} cpu_ns_per_get={:.1} client_ns_per_get={:.1} client_polls_per_get={:.4} link_copy_ns_per_get={:.1} link_flush_ns_per_get={:.1} turns_per_get={:.4} dose_ns_per_get={:.1} stage_ns_per_get={:.1} api_ns_per_get={:.1} api_calls_per_get={:.2} matched={} mismatched={} unsent={} handed={} recorded_handed={} sent_bytes={} handed_bytes={} wall_ns={}",
            workload.name,
            samples.len(),
            spent.1 as f64 / gets,
            arm13::CLIENT_TICKS.get() as f64 / gets,
            arm13::CLIENT_POLLS.get() as f64 / gets,
            arm8::NET_COPY_NS.get() as f64 / gets,
            arm8::NET_FLUSH_NS.get() as f64 / gets,
            (pump.turn - turn0) as f64 / gets,
            arm22::DOSE_TICKS.get() as f64 / gets,
            arm23::STAGE_TICKS.get() as f64 / gets,
            crate::net::arm23::API_TICKS.get() as f64 / gets,
            crate::net::arm23::API_CALLS.get() as f64 / gets,
            arm23::MATCHED.get(),
            arm23::MISMATCHED.get(),
            arm23::UNSENT.get(),
            arm23::HANDED.get(),
            arm23::RECORDED_HANDED.get(),
            arm23::SENT_BYTES.get(),
            arm23::HANDED_BYTES.get(),
            spent.0,
        );
        println!("PAIRPROF43 pass={pass} {}", crate::net::arm43::take());
        println!("PAIRPROF44 pass={pass} {}", crate::net::arm44::take());
        println!("PAIRPROF45 pass={pass} {}", crate::net::arm45::take());
        println!("PAIRPROF46 arm={arm} pass={pass} {} {}", crate::net::arm46::take(gets), crate::net::arm46::clocked(gets));
        println!("PAIRPROF22 curve pass={pass} {}", arm22::curve());
        crate::net::arm24::report(pass);
        crate::net::arm27::report(&arm, pass);
        crate::net::arm29::report(&arm, pass);
        assert_eq!(hits, samples.len(), "every GET of the pass is a hit");
    }
    arm23::end_turn(u64::MAX);
    println!(
        "PAIRPROF23 end arm={arm} turns={} matched={} mismatched={} unsent={} handed={} recorded_handed={} ended={}",
        pump.turn,
        arm23::MATCHED.get(),
        arm23::MISMATCHED.get(),
        arm23::UNSENT.get(),
        arm23::HANDED.get(),
        arm23::RECORDED_HANDED.get(),
        arm23::ended(),
    );
}

/// Plays the record at the path into a client. With PAIRPROF_LINK=1 the client runs over the simulated link
/// and a stub takes its datagrams at the owner's end; PAIRPROF_ROUND=1 runs each turn as a controller round.
pub(crate) fn pairprof23_client(path: &str) {
    use crate::net::{arm22, arm23};
    let set = |name: &str| std::env::var(name).is_ok_and(|value| value == "1");
    let (link, rounds) = (set("PAIRPROF_LINK"), set("PAIRPROF_ROUND"));
    arm23::STAGE.set(set("PAIRPROF_STAGE"));
    arm23::LEAD.set(std::env::var("PAIRPROF_LEAD").ok().and_then(|text| text.parse().ok()).unwrap_or(0));
    let draws = arm23::load(std::fs::read(path).expect("the record's file"));
    arm22::set_draws(0, draws);
    arm22::MODE.set(arm22::CLIENT);
    dose22();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let (client_pool, stub_pool) = (pool(), pool());
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let arm = match (link, rounds) {
        (false, false) => "client-lean",
        (false, true) => "client-lean-round",
        (true, false) => "client-link",
        (true, true) => "client-link-round",
    };
    if link {
        let (client_end, owner_end, net) = network(64, 8384, SESSION, [Faults::default(); 2]);
        let mut pump = Replay23 {
            turn: 0,
            stub: Some(Stub23 {
                net,
                end: owner_end,
                pool: &stub_pool,
            }),
            rounds,
        };
        let mut client = client(
            0,
            &client_pool,
            &releases,
            Box::default(),
            client_end,
            &mut pump,
        )
        .map_err(|_| "no session")
        .expect("the session opened");
        passes23(arm, &mut client, &mut pump);
    } else {
        let mut pump = Replay23 {
            turn: 0,
            stub: None,
            rounds,
        };
        let mut client = client(
            0,
            &client_pool,
            &releases,
            Box::default(),
            arm23::ReplayEnd::new(&client_pool),
            &mut pump,
        )
        .map_err(|_| "no session")
        .expect("the session opened");
        passes23(arm, &mut client, &mut pump);
    }
    arm22::MODE.set(arm22::OFF);
}

/// The client's side of the two-core loop of bet 47: one timed poll a turn, on the shared counter.
struct Cores47<'n> {
    /// Polls a turn at most; the turn ends at the first poll that moved a datagram.
    polls: u64,
    net: Rc<RefCell<Net<'n>>>,
    shared: Arc<crate::net::arm47::Shared>,
    sums: crate::net::arm47::Sums,
    extra: crate::net::arm48::Extra,
    turn: u64,
    last_end: u64,
}

impl<'m> Pump<'m, LinkEnd<'m>> for Cores47<'_> {
    fn now_us(&self) -> u64 {
        crate::net::arm47::now_us(&self.shared)
    }

    fn turn(&mut self, client: &mut Client<'m, LinkEnd<'m>>) {
        for _ in 0..self.polls {
            if self.poll47(client) {
                break;
            }
        }
    }

    fn idle(&mut self, _quiet_us: u64) {}
}

impl<'n> Cores47<'n> {
    /// One timed poll of the client; returns whether it moved a datagram.
    fn poll47<'m>(&mut self, client: &mut Client<'m, LinkEnd<'m>>) -> bool {
        use crate::net::arm13::{CLIENT_POLLS, CLIENT_TICKS, polled};
        use crate::net::{arm8, arm47};
        let now = arm47::now_us(&self.shared);
        self.net.borrow_mut().advance(self.turn);
        let moved = crate::net::arm26::CLIENT_MOVED.get();
        let inside = arm47::inside();
        let before = CLIENT_TICKS.get();
        let place29 = crate::net::arm29::place(1);
        crate::net::arm27::ahead();
        let from = arm8::ticks();
        self.sums.between += from - self.last_end;
        client_poll29(client, now, place29);
        polled(&CLIENT_TICKS, &CLIENT_POLLS, from);
        let end = arm8::ticks();
        let ticks = CLIENT_TICKS.get() - before;
        let sent = self.net.borrow_mut().drain47(1, |bytes| arm47::push(end, bytes));
        let received = (crate::net::arm26::CLIENT_MOVED.get() - moved).saturating_sub(sent);
        let busy = received != 0 || sent != 0;
        self.sums.book(busy, ticks, inside, received, sent);
        let new = busy && crate::net::arm48::take_new();
        self.extra.book(busy, ticks, inside, new, from);
        self.turn += 1;
        self.last_end = end;
        busy
    }

}
/// Moves the pass counter one step and waits until the owner's thread has acted on it.
fn step47(shared: &crate::net::arm47::Shared) {
    use std::sync::atomic::Ordering;
    let pass = shared.pass.0.load(Ordering::Relaxed) + 1;
    shared.pass.0.store(pass, Ordering::Release);
    while shared.seen.0.load(Ordering::Acquire) != pass {
        std::hint::spin_loop();
    }
}

/// The owner's thread of the two-core loop: the owner over its own link and disk, polled until `stop`.
fn owner47(shared: &Arc<crate::net::arm47::Shared>, conf: crate::net::arm47::Conf) {
    use crate::net::arm13::OWNER_TICKS;
    use crate::net::{arm8, arm13, arm22, arm47};
    use std::sync::atomic::Ordering;
    arm47::enter(1, shared, conf);
    crate::net::arm26::from_env();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let published: Vec<_> = (0..RECORDS.len()).map(|n| (n, record(n))).collect();
    let storage = heap_storage_on(SIM_PAYLOAD, BODY_CAP);
    let shape36 = crate::net::arm36::shape();
    let buffers = if shape36.set {
        crate::storage::volume_fixture::pools_with(
            TestPlatform::heap(4096),
            (16, shape36.buffer),
            (9, shape36.buffer),
            crate::storage::owner_fixture::HARDWARE_UNIT,
            0,
        )
    } else {
        arena_on(TestPlatform::heap(4096), 16, 8)
    };
    let receive = pool47();
    let objects: Vec<_> = published
        .iter()
        .map(|(n, bytes)| (key(*n as u8 + 1), RECORDS[*n].1, bytes.as_slice()))
        .collect();
    let (_client_end, owner_end, net) = network(64, 8384, SESSION, [Faults::default(); 2]);
    arm22::ACTOR.set(1);
    let (mut owner, control) = if crate::net::arm36::departs() {
        crate::net::owner_tests::start36(&storage, &buffers, &receive, &objects, vec![owner_end], shape36)
    } else {
        start(&storage, &buffers, &receive, &objects, vec![owner_end])
    };
    arm22::ACTOR.set(0);
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net: Rc::clone(&net),
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut disk = arm47::Disk::default();
    let mut sums = arm47::Sums::default();
    let mut extra = crate::net::arm48::Extra::default();
    let mut seen = 0;
    shared.up.store(true, Ordering::Release);
    let mut last_end = arm8::ticks();
    while !shared.stop.load(Ordering::Relaxed) {
        let pass = shared.pass.0.load(Ordering::Relaxed);
        if pass != seen {
            if pass & 1 == 1 {
                arm8::NETCOLD.set(shared.netcold.load(Ordering::Relaxed));
                arm13::SWITCHES.set(shared.switches.load(Ordering::Relaxed));
                arm8::reset();
                arm13::reset();
                crate::net::arm24::reset();
                crate::net::arm27::reset();
                crate::net::arm29::reset();
                sums = arm47::Sums::default();
                extra = crate::net::arm48::Extra::default();
                crate::net::arm48::LINK_RECV.set(0);
                crate::net::arm48::LINK_SEND.set(0);
                sums.from = arm8::ticks();
            } else {
                sums.span = arm8::ticks() - sums.from;
                extra.publish();
                crate::net::arm48::OWNER_LINK[0].store(crate::net::arm48::LINK_RECV.get(), Ordering::Relaxed);
                crate::net::arm48::OWNER_LINK[1].store(crate::net::arm48::LINK_SEND.get(), Ordering::Relaxed);
                for (cell, word) in shared.figures.iter().zip(sums.words()) {
                    cell.store(word, Ordering::Relaxed);
                }
                crate::net::arm27::report("owner47", pass / 2 - 1);
                crate::net::arm24::report(pass / 2 - 1);
            }
            seen = pass;
            shared.seen.0.store(pass, Ordering::Release);
            last_end = arm8::ticks();
        }
        let now = arm8::ticks();
        let held = pump.control.outstanding();
        let ended = disk.ended(now);
        let mut landed = false;
        if ended != 0 {
            pump.control.tick(ended);
            landed = pump.control.outstanding() != held;
        }
        let before = pump.control.outstanding();
        net.borrow_mut().advance(pump.turn);
        let received = pump.owner.report().received;
        let inside = arm47::inside();
        let ticks = OWNER_TICKS.get();
        let micros = arm47::now_us(shared);
        sums.between += arm8::ticks() - last_end;
        pump.poll26(micros, landed);
        let end = arm8::ticks();
        let ticks = OWNER_TICKS.get() - ticks;
        let sent = net.borrow_mut().drain47(0, |bytes| arm47::push(end, bytes));
        let after = pump.control.outstanding();
        let submitted = after.saturating_sub(before);
        disk.submitted(submitted, end, conf.disk);
        sums.commands += submitted as u64;
        let received = pump.owner.report().received - received;
        let busy = landed || received != 0 || sent != 0 || after != before;
        sums.book(busy, ticks, inside, received, sent);
        extra.book(busy, ticks, inside, submitted != 0, now);
        pump.turn += 1;
        last_end = end;
    }
}

/// A packet pool of the window and batch `arm36` names.
fn pool47() -> PacketPool<'static> {
    let window = crate::net::arm36::window();
    let batch = crate::net::arm36::batch();
    if window == 4 && batch == 8 {
        pool()
    } else {
        crate::net::packet::test_pool(4 * window + 16 + batch, batch).unwrap()
    }
}

/// The pair's loop of bet 47: the owner on a thread of its own, the client and its GETs on another.
pub(crate) fn pairprof47_cores(conf: crate::net::arm47::Conf) {
    use std::sync::atomic::Ordering;
    let shared = crate::net::arm47::shared();
    std::thread::scope(|scope| {
        let owner = std::thread::Builder::new()
            .name("owner47".into())
            .stack_size(64 << 20)
            .spawn_scoped(scope, || owner47(&shared, conf))
            .expect("the owner's thread");
        let client = std::thread::Builder::new()
            .name("client47".into())
            .stack_size(64 << 20)
            .spawn_scoped(scope, || client47(&shared, conf))
            .expect("the client's thread");
        let ended = client.join();
        shared.stop.store(true, Ordering::Release);
        owner.join().expect("the owner's thread ended");
        ended.expect("the client's thread ended");
    });
}

/// The client's thread of the two-core loop: the passes of `pairprof13_loop` over the ring.
fn client47(shared: &Arc<crate::net::arm47::Shared>, conf: crate::net::arm47::Conf) {
    use crate::net::{arm8, arm13, arm47};
    use std::sync::atomic::Ordering;
    arm47::enter(0, shared, conf);
    let var = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    };
    let requests = var("PAIRPROF_REQUESTS", 20_000);
    let passes = var("PAIRPROF_PASSES", 3);
    let rate = var("PAIRPROF_RATE", 1_000_000);
    let settle = var("SETTLE47", 300_000);
    let warm48 = var("WARM48", 0);
    let workload: &'static Workload = match crate::net::arm48::weights() {
        Some(weights) => Box::leak(Box::new(Workload { name: "weights48", weights })),
        None => &PAIRPROF_WORKLOADS[var("PAIRPROF_WORKLOAD", 0) as usize],
    };
    crate::net::arm26::from_env();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let arms = std::env::var("PAIRPROF_ARMS").unwrap_or_else(|_| "tree:0:0".to_owned());
    let arms: Vec<(String, bool, u64)> = arms
        .split(',')
        .map(|text| {
            let parts: Vec<&str> = text.split(':').collect();
            (parts[0].to_owned(), parts[1] == "1", parts[2].parse().expect("a word of switches"))
        })
        .collect();
    let client_pool = pool47();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, _owner_end, net) = network(64, 8384, SESSION, [Faults::default(); 2]);
    while !shared.up.load(Ordering::Acquire) {
        std::hint::spin_loop();
    }
    let mut pump = Cores47 {
        polls: var("POLLS47", 1).max(1),
        net: Rc::clone(&net),
        shared: Arc::clone(shared),
        sums: arm47::Sums::default(),
        extra: crate::net::arm48::Extra::default(),
        turn: 0,
        last_end: arm8::ticks(),
    };
    let mut client = client(0, &client_pool, &releases, Box::default(), client_end, &mut pump)
        .map_err(|_| "no session")
        .expect("the session opened");
    println!(
        "PAIRPROF47 cores={}:{} disk={} window={} batch={} polls={}",
        conf.cpus[0],
        conf.cpus[1],
        conf.disk,
        crate::net::arm36::window(),
        crate::net::arm36::batch(),
        pump.polls
    );
    for round in 0..passes * arms.len() as u64 {
        let pass = round / arms.len() as u64;
        let (arm, netcold, switches) = arms[((round + pass) % arms.len() as u64) as usize].clone();
        arm8::NETCOLD.set(netcold);
        arm13::SWITCHES.set(switches);
        arm8::reset();
        arm13::reset();
        crate::net::arm24::reset();
        crate::net::arm27::reset();
        crate::net::arm23::reset();
        crate::net::arm26::reset(pass + 1);
        crate::net::arm29::reset();
        shared.netcold.store(netcold, Ordering::Relaxed);
        shared.switches.store(switches, Ordering::Relaxed);
        let (rate48, requests48) = if pass == 0 && warm48 != 0 { (1_000_000, warm48) } else { (rate, requests) };
        let plan = Plan {
            workload,
            rate: rate48,
            requests: requests48,
            seed: 3 + pass,
            previous: "none".into(),
            started_unix_ms: 0,
        };
        let mut samples = Vec::with_capacity(requests as usize);
        for cell in [&arm47::PULL_NS, &arm47::PULLED, &arm47::PULLS, &arm47::PULL_HITS] {
            cell.set(0);
        }
        step47(shared);
        pump.sums = arm47::Sums::default();
        pump.extra = crate::net::arm48::Extra::default();
        crate::net::arm48::LINK_RECV.set(0);
        crate::net::arm48::LINK_SEND.set(0);
        pump.sums.from = arm8::ticks();
        pump.last_end = pump.sums.from;
        open_loop(&mut client, &mut pump, &plan, SIM_WAIT_US, &mut samples);
        pump.sums.span = arm8::ticks() - pump.sums.from;
        let until = arm8::ticks() + settle;
        while arm8::ticks() < until || arm47::in_flight(shared, 0) || arm47::in_flight(shared, 1) {
            pump.turn(&mut client);
        }
        step47(shared);
        let hits = samples
            .iter()
            .filter(|sample| sample.stratum == Stratum::Hit)
            .count();
        let gets = samples.len() as f64;
        let decide_us: u64 = samples
            .iter()
            .map(|sample| sample.decided_us - sample.admitted_us)
            .sum();
        let mut owner = [0_u64; arm47::FIGURES];
        for (word, cell) in owner.iter_mut().zip(&shared.figures) {
            *word = cell.load(Ordering::Relaxed);
        }
        println!(
            "PAIRPROF47 arm={arm} pass={pass} workload={} requests={} hits={hits} decide_us_per_get={:.3} acks_per_get={:.4} client_took={:.4} client_pulls_per_get={:.1} {} {}",
            workload.name,
            samples.len(),
            decide_us as f64 / gets,
            (owner[8] as f64 - gets) / gets,
            if arm47::PULL_HITS.get() == 0 { 0.0 } else { arm47::PULLED.get() as f64 / arm47::PULL_HITS.get() as f64 },
            arm47::PULLS.get() as f64 / gets,
            arm47::Sums::line("client", pump.sums.words(), gets),
            arm47::Sums::line("owner", owner, gets),
        );
        println!(
            "PAIRPROF48 arm={arm} pass={pass} slots={}{}{} client_link_recv_ns_per_get={:.1} client_link_send_ns_per_get={:.1} owner_link_recv_ns_per_get={:.1} owner_link_send_ns_per_get={:.1}",
            crate::net::arm48::slots(),
            crate::net::arm48::Extra::line("client", pump.extra.words(), pump.sums.span),
            crate::net::arm48::Extra::line("owner", crate::net::arm48::Extra::published(), owner[12]),
            crate::net::arm48::LINK_RECV.get() as f64 / gets,
            crate::net::arm48::LINK_SEND.get() as f64 / gets,
            crate::net::arm48::OWNER_LINK[0].load(Ordering::Relaxed) as f64 / gets,
            crate::net::arm48::OWNER_LINK[1].load(Ordering::Relaxed) as f64 / gets,
        );
        crate::net::arm27::report(&arm, pass);
        assert_eq!(hits, samples.len(), "every GET of the pass is a hit");
    }
    drop(client);
}

// Research case of bet 49 of the outside seat outside-explore-hit-ns: a hit beside and behind a fill.

/// A fill's place in its upload.
#[derive(Clone, Copy)]
enum Stage49 {
    Idle,
    Preparing(RequestId),
    Supplying(RequestId, u32),
    Retiring(RequestId),
}

/// The fills of the writing client: one object under one key, each fill at the next version, stepped a turn
/// at a time.
struct Fill49 {
    stage: Stage49,
    object: Vec<u8>,
    metadata: u32,
    body: u32,
    version: u64,
    key: u8,
}

impl Fill49 {
    fn begin<'m>(&mut self, writer: &mut Client<'m, LinkEnd<'m>>, now: u64) {
        self.version += 1;
        let id = writer
            .put(key(self.key), crate::storage::CacheVersion(self.version), now, SIM_WAIT_US)
            .expect("a PUT slot");
        self.stage = Stage49::Preparing(id);
    }

    /// One step ahead of a turn; whether the fill is still in flight behind it.
    fn step<'m>(&mut self, writer: &mut Client<'m, LinkEnd<'m>>) -> bool {
        loop {
            match self.stage {
                Stage49::Idle => return false,
                Stage49::Preparing(id) => match writer.prepare(id, self.metadata, self.body, PUT_TTL_MS) {
                    Err(PrepareRefused::Phase) if writer.put_outcome(id).is_none() => return true,
                    prepared => {
                        assert_eq!(prepared, Ok(()), "{:?}", writer.put_outcome(id));
                        self.stage = Stage49::Supplying(id, 0);
                    }
                },
                Stage49::Supplying(id, mut next) => {
                    let count = self.object.len().div_ceil(FRAGMENT_LEN as usize) as u32;
                    if let Some(outcome) = writer.put_outcome(id) {
                        assert_eq!(outcome, UploadOutcome::Published, "fragments supplied: {next} of {count}");
                        assert_eq!(next, count, "every fragment was supplied");
                        self.stage = Stage49::Retiring(id);
                        continue;
                    }
                    while next < count {
                        let start = next as usize * FRAGMENT_LEN as usize;
                        let piece = &self.object[start..self.object.len().min(start + FRAGMENT_LEN as usize)];
                        match writer.supply(id, next, piece) {
                            Ok(_) => next += 1,
                            Err(SupplyRefused::Slots | SupplyRefused::NotReady) => break,
                            Err(refused) => panic!("fragment {next}: {refused:?}"),
                        }
                    }
                    self.stage = Stage49::Supplying(id, next);
                    return true;
                }
                Stage49::Retiring(id) => {
                    if writer.retire(id) {
                        self.stage = Stage49::Idle;
                        return false;
                    }
                    return true;
                }
            }
        }
    }
}

/// The pair of bet 49: the owner's pump, both links, and the writing client's time in its polls.
struct Duo49<'p, 'o, 's, 'a, 'r, 'n, 'm> {
    pump: &'p mut Simulated<'o, 's, 'a, 'r, 'n>,
    nets: [Rc<RefCell<Net<'m>>>; 2],
    writer_ticks: u64,
    fill: Fill49,
    /// By the turn modulo 40: the owner's ticks and polls, then the reading client's ticks.
    by_turn: [[u64; 3]; 40],
    /// Turns since the last event ended.
    offset: usize,
    /// By the turn behind the event: the owner's ticks, the turns, the maintenance calls, the reading client's ticks.
    by_offset: Vec<[u64; 4]>,
    /// Turns left to print.
    trace: u64,
}

impl<'m> Duo49<'_, '_, '_, '_, '_, '_, 'm> {
    /// One turn: both links, the reading client's timed poll, the writing client's poll, the disk, the
    /// owner's timed poll.
    fn turn(&mut self, reader: &mut Client<'m, LinkEnd<'m>>, writer: &mut Client<'m, LinkEnd<'m>>) {
        use crate::net::arm13::{CLIENT_POLLS, CLIENT_TICKS, polled};
        let turn = self.pump.turn;
        let now = turn * TURN_US;
        self.nets[0].borrow_mut().advance(turn);
        self.nets[1].borrow_mut().advance(turn);
        let from = crate::net::arm8::ticks();
        client_poll29(reader, now, 0);
        polled(&CLIENT_TICKS, &CLIENT_POLLS, from);
        let client_spent = crate::net::arm8::ticks() - from;
        let from = crate::net::arm8::ticks();
        let _ = writer.poll(now);
        self.writer_ticks += crate::net::arm8::ticks() - from;
        let held = self.pump.control.outstanding();
        self.pump.control.tick(64);
        let landed = self.pump.control.outstanding() != held;
        let before = crate::net::arm13::OWNER_TICKS.get();
        let seen = (
            self.pump.owner.report().maintained,
            self.pump.control.accepted(crate::storage::Operation::Read),
            self.pump.control.accepted(crate::storage::Operation::Write),
            self.pump.owner.report().received,
            self.pump.owner.report().sent,
        );
        self.pump.poll26(now, landed);
        let at = &mut self.by_turn[(turn % 40) as usize];
        at[0] += crate::net::arm13::OWNER_TICKS.get() - before;
        at[1] += 1;
        at[2] += client_spent;
        let owner_spent = crate::net::arm13::OWNER_TICKS.get() - before;
        let maintained = self.pump.owner.report().maintained - seen.0;
        let slot = self.offset.min(self.by_offset.len() - 1);
        let row = &mut self.by_offset[slot];
        row[0] += owner_spent;
        row[1] += 1;
        row[2] += maintained;
        row[3] += client_spent;
        self.offset += 1;
        if self.trace != 0 {
            self.trace -= 1;
            println!(
                "PAIRPROF49T turn={turn} offset={} owner_ns={owner_spent} reader_ns={client_spent} held={held}->{} landed={landed} reads={} writes={} received={} sent={} maintained={maintained}",
                self.offset - 1,
                self.pump.control.outstanding(),
                self.pump.control.accepted(crate::storage::Operation::Read) - seen.1,
                self.pump.control.accepted(crate::storage::Operation::Write) - seen.2,
                self.pump.owner.report().received - seen.3,
                self.pump.owner.report().sent - seen.4,
            );
        }
        self.pump.turn += 1;
    }

    /// The sums an event or a hit is read from: the owner's ticks, the reading client's, the writing
    /// client's, and the turn.
    fn mark(&self) -> [u64; 4] {
        use crate::net::arm13::{CLIENT_TICKS, OWNER_TICKS};
        [OWNER_TICKS.get(), CLIENT_TICKS.get(), self.writer_ticks, self.pump.turn]
    }

    fn since(&self, mark: [u64; 4]) -> [u64; 4] {
        let now = self.mark();
        [now[0] - mark[0], now[1] - mark[1], now[2] - mark[2], now[3] - mark[3]]
    }

    /// One GET of record `n` by the reading client, from its admission to its retire, with the fill stepped
    /// ahead of each turn.
    ///
    /// # Panics
    ///
    /// Unless the GET is a hit that delivers `expected`.
    fn hit(
        &mut self,
        reader: &mut Client<'m, LinkEnd<'m>>,
        writer: &mut Client<'m, LinkEnd<'m>>,
        wanted: [u8; 32],
        expected: &[u8],
    ) -> [u64; 4] {
        let mark = self.mark();
        let now = self.pump.turn * TURN_US;
        let id = reader
            .get(wanted, 64, BODY_CAP as u32, now, SIM_WAIT_US)
            .expect("a GET slot");
        let (mut taken, mut exact) = (0, true);
        loop {
            self.fill.step(writer);
            self.turn(reader, writer);
            while let Some(fragment) = reader.take(id) {
                let bytes = fragment.bytes();
                exact &= expected
                    .get(taken..taken + bytes.len())
                    .is_some_and(|want| crate::net::arm27::equal(want, bytes));
                taken += bytes.len();
            }
            if let Some(outcome) = reader.outcome(id) {
                assert_eq!(outcome, Outcome::Complete, "the GET is a hit");
                assert!(exact && taken == expected.len(), "a hit's bytes are its record");
                while !reader.retire(id) {
                    self.fill.step(writer);
                    self.turn(reader, writer);
                }
                return self.since(mark);
            }
        }
    }

    /// Removes the fills' key from the owner by the owner's own call, then runs two turns.
    fn invalidate(&mut self, reader: &mut Client<'m, LinkEnd<'m>>, writer: &mut Client<'m, LinkEnd<'m>>) {
        if self.fill.version != 0 {
            self.pump
                .owner
                .invalidate(&key(self.fill.key), 2, &mut crate::storage::WorkBudget::new(1024))
                .expect("the key was published");
        }
        self.turn(reader, writer);
        self.turn(reader, writer);
    }

    /// A GET of a key the owner never published, by the reading client.
    fn miss(&mut self, reader: &mut Client<'m, LinkEnd<'m>>, writer: &mut Client<'m, LinkEnd<'m>>) -> [u64; 4] {
        let mark = self.mark();
        let now = self.pump.turn * TURN_US;
        let id = reader
            .get(key(MISS49), 64, BODY_CAP as u32, now, SIM_WAIT_US)
            .expect("a GET slot");
        loop {
            self.turn(reader, writer);
            if let Some(outcome) = reader.outcome(id) {
                assert_eq!(outcome, Outcome::Missing, "the key was never published");
                while !reader.retire(id) {
                    self.turn(reader, writer);
                }
                return self.since(mark);
            }
        }
    }

    /// A GET of record `n` by the writing client, its bytes taken and dropped.
    fn other(&mut self, reader: &mut Client<'m, LinkEnd<'m>>, writer: &mut Client<'m, LinkEnd<'m>>, n: usize) -> [u64; 4] {
        let mark = self.mark();
        let now = self.pump.turn * TURN_US;
        let id = writer
            .get(key(n as u8 + 1), 64, BODY_CAP as u32, now, SIM_WAIT_US)
            .expect("a GET slot");
        loop {
            self.turn(reader, writer);
            while let Some(fragment) = writer.take(id) {
                drop(fragment);
            }
            if let Some(outcome) = writer.outcome(id) {
                assert_eq!(outcome, Outcome::Complete, "the writing client's GET is a hit");
                while !writer.retire(id) {
                    self.turn(reader, writer);
                }
                return self.since(mark);
            }
        }
    }

    /// One fill from its PUT to its retire, with no GET beside it.
    fn fill(&mut self, reader: &mut Client<'m, LinkEnd<'m>>, writer: &mut Client<'m, LinkEnd<'m>>) -> [u64; 4] {
        let mark = self.mark();
        self.fill.begin(writer, self.pump.turn * TURN_US);
        while self.fill.step(writer) {
            self.turn(reader, writer);
        }
        self.since(mark)
    }
}

/// The key of bet 49's misses, which no fixture publishes and no fill writes.
const MISS49: u8 = 11;

/// What stands at the head of a cycle of `pairprof49_loop`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Event49 {
    None,
    Fill,
    Get,
    Miss,
    MissFill,
    Beside,
    Fresh,
    FreshInv,
    Follow,
    BesideSame,
}

/// The sums of one mode in one pass.
struct Sums49 {
    cycles: u64,
    /// The event: the owner's ticks, the reading client's, the writing client's, the turns, the hits inside.
    event: [u64; 5],
    /// The hits that began while the fill was in flight: the owner's ticks, the reading client's, the turns.
    beside: [u64; 3],
    /// The settle turns behind the event: the owner's ticks.
    settle: u64,
    /// By place behind the event: the owner's ticks, the reading client's, the turns.
    places: Vec<[u64; 3]>,
}

/// Hits beside and behind a fill over the simulated owner, timed: for each mode of `MODES49` (`none`,
/// `fill`, `get`, `miss`, `missfill`, `beside`), `CYCLES49` cycles of the mode's event, `SETTLE49` turns
/// and `K49` GETs of record `HIT49`, in `PASSES49` passes, the modes' order turning by one a pass. The fill
/// is an object of `FILLMETA49` + `FILL49` bytes under one key at rising versions, by a second client that
/// holds PUT permission; `WGET49` is the record that client reads in mode `get`.
pub(crate) fn pairprof49_loop() {
    use crate::net::{arm8, arm13};
    let var = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    };
    let hit = var("HIT49", 0) as usize;
    let (fill_body, fill_metadata) = (var("FILL49", 8_192) as usize, var("FILLMETA49", 48) as usize);
    let other = var("WGET49", 0) as usize;
    let (k, cycles, warm, passes) = (var("K49", 20) as usize, var("CYCLES49", 400), var("WARMCYC49", 20), var("PASSES49", 4));
    let (settle, tail) = (var("SETTLE49", 0), var("TAIL49", 8));
    let modes: Vec<(String, Event49)> = std::env::var("MODES49")
        .unwrap_or_else(|_| "none,fill".to_owned())
        .split(',')
        .map(|name| {
            let event = match name {
                "none" => Event49::None,
                "fill" => Event49::Fill,
                "get" => Event49::Get,
                "miss" => Event49::Miss,
                "missfill" => Event49::MissFill,
                "beside" => Event49::Beside,
                "fresh" => Event49::Fresh,
                "freshinv" => Event49::FreshInv,
                "follow" => Event49::Follow,
                "besidesame" => Event49::BesideSame,
                _ => panic!("MODES49 names {name}"),
            };
            (name.to_owned(), event)
        })
        .collect();
    crate::net::arm26::from_env();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let published: Vec<_> = (0..RECORDS.len()).map(|n| (n, record(n))).collect();
    let storage = heap_storage_on(var("PAYLOAD49", SIM_PAYLOAD as u64) as usize, BODY_CAP);
    let shape36 = crate::net::arm36::shape();
    let buffers = if shape36.set {
        crate::storage::volume_fixture::pools_with(
            TestPlatform::heap(4096),
            (16, shape36.buffer),
            (9, shape36.buffer),
            crate::storage::owner_fixture::HARDWARE_UNIT,
            0,
        )
    } else {
        arena_on(TestPlatform::heap(4096), 16, 8)
    };
    let sourced = arena_on(TestPlatform::heap(4096), SOURCES, 1);
    let pool36 = || {
        let window = crate::net::arm36::window();
        let batch = crate::net::arm36::batch();
        if window == 4 && batch == 8 {
            pool()
        } else {
            crate::net::packet::test_pool(4 * window + 16 + batch, batch).unwrap()
        }
    };
    let (receive, reader_pool, writer_pool) = (pool36(), pool36(), pool36());
    let mut budget = EngineBudget::new(1 << 20);
    let releases = [
        Releases::new(4, &mut budget).unwrap(),
        Releases::new(4, &mut budget).unwrap(),
    ];
    let objects: Vec<_> = published
        .iter()
        .map(|(n, bytes)| (key(*n as u8 + 1), RECORDS[*n].1, bytes.as_slice()))
        .collect();
    let faults = [Faults::default(); 2];
    let (reader_end, reader_owner, reader_net) = network(64, 8384, SESSION, faults);
    let (writer_end, writer_owner, writer_net) = network(64, 8384, SESSION + 1, faults);
    crate::net::arm22::ACTOR.set(1);
    let ends = vec![reader_owner, writer_owner];
    let (mut owner, control) = if crate::net::arm36::departs() {
        crate::net::owner_tests::start36(&storage, &buffers, &receive, &objects, ends, shape36)
    } else {
        start(&storage, &buffers, &receive, &objects, ends)
    };
    crate::net::arm22::ACTOR.set(0);
    let sources = crate::net::memory::sources(&sourced, SOURCES, &mut budget).unwrap();
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net: Rc::clone(&writer_net),
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut writer = client(1, &writer_pool, &releases[1], sources, writer_end, &mut pump)
        .map_err(|_| "no session")
        .expect("the writing client's session opened");
    pump.net = Rc::clone(&reader_net);
    let mut reader = client(0, &reader_pool, &releases[0], Box::default(), reader_end, &mut pump)
        .map_err(|_| "no session")
        .expect("the reading client's session opened");
    let mut duo = Duo49 {
        pump: &mut pump,
        nets: [reader_net, writer_net],
        writer_ticks: 0,
        by_turn: [[0; 3]; 40],
        offset: 0,
        by_offset: vec![[0; 4]; 4 * k + tail as usize + 1],
        trace: 0,
        fill: Fill49 {
            stage: Stage49::Idle,
            object: payload(fill_metadata + fill_body, 0x4949),
            metadata: fill_metadata as u32,
            body: fill_body as u32,
            version: 0,
            key: PUT_KEY,
        },
    };
    let expected = record(hit);
    let object = duo.fill.object.clone();
    let follow_at = var("FOLLOWAT49", 2);
    println!(
        "PAIRPROF49 hit={}+{} fill={fill_body}+{fill_metadata} other={other} k={k} cycles={cycles} warm={warm} settle={settle} tail={tail} shape_set={} window={} batch={}",
        RECORDS[hit].0,
        RECORDS[hit].1,
        shape36.set,
        crate::net::arm36::window(),
        crate::net::arm36::batch()
    );
    for round in 0..passes * modes.len() as u64 {
        let pass = round / modes.len() as u64;
        let (name, event) = modes[((round + pass) % modes.len() as u64) as usize].clone();
        arm8::reset();
        arm13::reset();
        duo.by_turn = [[0; 3]; 40];
        duo.by_offset.iter_mut().for_each(|row| *row = [0; 4]);
        let (hit_key, hit_bytes): ([u8; 32], &[u8]) = match event {
            Event49::Fresh | Event49::FreshInv | Event49::Follow | Event49::BesideSame => (key(PUT_KEY), &object),
            _ => (key(hit as u8 + 1), &expected),
        };
        let mut sums = Sums49 {
            cycles: 0,
            event: [0; 5],
            beside: [0; 3],
            settle: 0,
            places: vec![[0; 3]; k],
        };
        for cycle in 0..warm + cycles {
            let counted = cycle >= warm;
            if cycle == warm && pass + 1 == passes {
                duo.trace = var("TRACE49", 0);
                println!("PAIRPROF49T mode={name} cycle={cycle}");
            }
            if matches!(event, Event49::FreshInv | Event49::Follow) {
                duo.invalidate(&mut reader, &mut writer);
            }
            let mark = duo.mark();
            let mut inside = 0;
            match event {
                Event49::None => {}
                Event49::Fill | Event49::Fresh | Event49::FreshInv => {
                    duo.fill(&mut reader, &mut writer);
                }
                Event49::Get => {
                    duo.other(&mut reader, &mut writer, other);
                }
                Event49::Miss => {
                    duo.miss(&mut reader, &mut writer);
                }
                Event49::MissFill => {
                    duo.miss(&mut reader, &mut writer);
                    duo.fill(&mut reader, &mut writer);
                }
                Event49::Follow => {
                    duo.fill.begin(&mut writer, duo.pump.turn * TURN_US);
                    for _ in 0..follow_at {
                        duo.fill.step(&mut writer);
                        duo.turn(&mut reader, &mut writer);
                    }
                    let spent = duo.hit(&mut reader, &mut writer, hit_key, hit_bytes);
                    inside += 1;
                    if counted {
                        for (sum, part) in sums.beside.iter_mut().zip([spent[0], spent[1], spent[3]]) {
                            *sum += part;
                        }
                    }
                    while duo.fill.step(&mut writer) {
                        duo.turn(&mut reader, &mut writer);
                    }
                }
                Event49::Beside | Event49::BesideSame => {
                    duo.fill.begin(&mut writer, duo.pump.turn * TURN_US);
                    while duo.fill.step(&mut writer) {
                        let spent = duo.hit(&mut reader, &mut writer, hit_key, hit_bytes);
                        inside += 1;
                        if counted {
                            for (sum, part) in sums.beside.iter_mut().zip([spent[0], spent[1], spent[3]]) {
                                *sum += part;
                            }
                        }
                    }
                }
            }
            let spent = duo.since(mark);
            let mark = duo.mark();
            for _ in 0..settle {
                duo.turn(&mut reader, &mut writer);
            }
            let settled = duo.since(mark)[0];
            duo.offset = 0;
            if counted {
                sums.cycles += 1;
                for (sum, part) in sums.event.iter_mut().zip([spent[0], spent[1], spent[2], spent[3], inside]) {
                    *sum += part;
                }
                sums.settle += settled;
            }
            for place in 0..k {
                let spent = duo.hit(&mut reader, &mut writer, hit_key, hit_bytes);
                if counted {
                    for (sum, part) in sums.places[place].iter_mut().zip([spent[0], spent[1], spent[3]]) {
                        *sum += part;
                    }
                }
            }
            for _ in 0..tail {
                duo.turn(&mut reader, &mut writer);
            }
        }
        if std::env::var_os("DIAG49").is_some() {
            let by = |field: usize, per: usize| {
                duo.by_offset
                    .iter()
                    .map(|row| format!("{:.0}", row[field] as f64 / if per == 0 { 1.0 } else { row[1].max(1) as f64 }))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            println!("PAIRPROF49O pass={pass} mode={name} owner_by_offset={} maintained_by_offset={} turns_by_offset={}", by(0, 1), by(2, 0), by(1, 0));
            let row = |field: usize| {
                duo.by_turn
                    .iter()
                    .map(|at| format!("{:.0}", at[field] as f64 / at[1].max(1) as f64))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            println!("PAIRPROF49D pass={pass} mode={name} owner_by_turn={} client_by_turn={}", row(0), row(2));
        }
        let n = sums.cycles as f64;
        let inside = sums.event[4].max(1) as f64;
        let column = |field: usize| {
            sums.places
                .iter()
                .map(|place| format!("{:.1}", place[field] as f64 / n))
                .collect::<Vec<_>>()
                .join(",")
        };
        println!(
            "PAIRPROF49 pass={pass} mode={name} cycles={} event_owner_ns={:.1} event_reader_ns={:.1} event_writer_ns={:.1} event_turns={:.3} event_hits={:.3} beside_owner_ns={:.1} beside_reader_ns={:.1} beside_turns={:.3} settle_owner_ns={:.1} fills={} owner={} client={} turns={}",
            sums.cycles,
            sums.event[0] as f64 / n,
            sums.event[1] as f64 / n,
            sums.event[2] as f64 / n,
            sums.event[3] as f64 / n,
            sums.event[4] as f64 / n,
            sums.beside[0] as f64 / inside,
            sums.beside[1] as f64 / inside,
            sums.beside[2] as f64 / inside,
            sums.settle as f64 / n,
            duo.fill.version,
            column(0),
            column(1),
            column(2),
        );
    }
    drop(reader);
    drop(writer);
}

// Research case of bet 50 of the outside seat outside-explore-hit-ns: hits at a busy owner among several clients.

/// One GET in flight of a client of bet 50.
struct Flight50 {
    id: RequestId,
    taken: usize,
    exact: bool,
    /// Decided, and waiting for its retire.
    decided: bool,
}

/// The owner's pump, every client's link, and the clients' time in their polls.
struct Many50<'p, 'o, 's, 'a, 'r, 'n, 'm> {
    pump: &'p mut Simulated<'o, 's, 'a, 'r, 'n>,
    nets: Vec<Rc<RefCell<Net<'m>>>>,
    client_ticks: u64,
    /// Turns left to print.
    trace: u64,
}

impl<'m> Many50<'_, '_, '_, '_, '_, '_, 'm> {
    /// One turn: every link, every client's poll, the disk, the owner's timed poll.
    fn turn(&mut self, clients: &mut [Client<'m, LinkEnd<'m>>]) {
        let turn = self.pump.turn;
        let now = turn * TURN_US;
        for net in &self.nets {
            net.borrow_mut().advance(turn);
        }
        let from = crate::net::arm8::ticks();
        for client in clients.iter_mut() {
            client_poll29(client, now, 0);
        }
        self.client_ticks += crate::net::arm8::ticks() - from;
        let held = self.pump.control.outstanding();
        self.pump.control.tick(1 << 16);
        let landed = self.pump.control.outstanding() != held;
        let before = crate::net::arm13::OWNER_TICKS.get();
        let seen = (self.pump.owner.report().received, self.pump.owner.report().sent);
        let mark = crate::net::arm50::mark();
        crate::net::arm50::count_from();
        self.pump.poll26(now, landed);
        crate::net::arm50::count_to();
        crate::net::arm50::owner_since(mark);
        if self.trace != 0 {
            self.trace -= 1;
            let tags = crate::net::arm50::mark();
            println!(
                "PAIRPROF50T turn={turn} owner_ns={} held={held}->{} landed={landed} received={} sent={} tags={},{},{},{}",
                crate::net::arm13::OWNER_TICKS.get() - before,
                self.pump.control.outstanding(),
                self.pump.owner.report().received - seen.0,
                self.pump.owner.report().sent - seen.1,
                tags[1] - mark[1],
                tags[2] - mark[2],
                tags[3] - mark[3],
                tags[4] - mark[4],
            );
        }
        self.pump.turn += 1;
    }
}

/// Hits at a busy owner among several clients, timed: `CLIENTS50` clients, each a principal with its own key,
/// session and link, each in a closed loop of `FLIGHT50` GETs in flight over `KEYS50` copies of record
/// `HIT50`; `PASSES50` passes of `GETS50` hits behind `WARM50` for each word of `FORMS50`, the words' order
/// turning by one a pass. `STAGGER50=S` starts client `p` at turn `p % S`, so the clients' frames of one turn
/// are of `S` phases of a hit, `STEP50` turns apart; 1 starts them together. `THINK50=J` admits a client's next
/// GET a drawn 0 to `J` turns behind the retire of its last, `FIXED50=D` exactly `D` turns behind it.
/// `ACTIVE50=A` lets the first `A` clients ask and leaves the others with their sessions open.
/// `SHAPE36=O:C:B:D` names the read operations (at least
/// the owner's request slots), the read commands, the buffers and the table.
pub(crate) fn pairprof50_loop() {
    use crate::net::{arm8, arm13, arm50};
    let var = arm50::number;
    let (count, flight) = (var("CLIENTS50", 1) as usize, var("FLIGHT50", 1) as usize);
    let hit = var("HIT50", 0) as usize;
    let total = count * flight;
    let keys = (var("KEYS50", total.min(8) as u64) as usize).max(1);
    let (gets, warm, passes) = (var("GETS50", 20_000), var("WARM50", 2_000), var("PASSES50", 4));
    let stagger = var("STAGGER50", 1).max(1);
    let (think, step) = (var("THINK50", 0), var("STEP50", 1));
    let fixed = var("FIXED50", 0);
    let active = var("ACTIVE50", count as u64) as usize;
    let mut draw = SplitMix64::new(var("SEED50", 0x50));
    let forms: Vec<u64> = std::env::var("FORMS50")
        .unwrap_or_else(|_| "0".to_owned())
        .split(',')
        .map(|text| text.parse().expect("FORMS50 holds numbers"))
        .collect();
    let share = (flight as u32).max(2);
    let slots = (count as u32 * share).max(4);
    crate::net::arm26::from_env();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let expected = record(hit);
    let objects: Vec<_> = (0..keys)
        .map(|k| (key(32 + k as u8), RECORDS[hit].1, expected.as_slice()))
        .collect();
    let shape36 = crate::net::arm36::shape();
    assert!(shape36.set && shape36.ops >= slots, "SHAPE36 names at least {slots} read operations");
    let storage = crate::storage::owner_fixture::heap_storage_limited_on(
        var("PAYLOAD50", SIM_PAYLOAD as u64) as usize,
        BODY_CAP,
        keys.max(8),
        2 * slots as usize + 16,
    );
    let buffers = crate::storage::volume_fixture::pools_with(
        TestPlatform::heap(4096),
        ((2 * slots).max(16), shape36.buffer),
        (9, shape36.buffer),
        crate::storage::owner_fixture::HARDWARE_UNIT,
        0,
    );
    let (window, batch) = (crate::net::arm36::window(), crate::net::arm36::batch());
    let receive = crate::net::packet::test_pool(64 + 4 * batch, batch).unwrap();
    let pools: Vec<_> = (0..count)
        .map(|_| crate::net::packet::test_pool(4 * window * share + 16 + batch, batch).unwrap())
        .collect();
    let releases: Vec<Releases> = (0..count)
        .map(|_| Releases::new(4 * share, &mut EngineBudget::new(1 << 20)).unwrap())
        .collect();
    let principals: Vec<u32> = (0..count).map(|p| 0x1000_0000 + p as u32).collect();
    let key_bytes: Vec<[u8; 32]> = (0..count)
        .map(|p| {
            let mut bytes = [0x6B; 32];
            bytes[..8].copy_from_slice(&(p as u64 + 1).to_le_bytes());
            bytes
        })
        .collect();
    let entries: Vec<crate::net::KeyEntry<'_>> = principals
        .iter()
        .zip(&key_bytes)
        .map(|(&principal, key)| crate::net::KeyEntry { principal, key })
        .collect();
    let faults = [Faults::default(); 2];
    let (mut client_ends, mut owner_ends, mut nets) = (Vec::new(), Vec::new(), Vec::new());
    for p in 0..count {
        let (client_end, owner_end, net) = network(64.max(16 * share as usize), 8384, SESSION + p as u64, faults);
        client_ends.push(client_end);
        owner_ends.push(owner_end);
        nets.push(net);
    }
    crate::net::arm22::ACTOR.set(1);
    let (mut owner, control) = crate::net::owner_tests::start50(
        &storage,
        &buffers,
        &receive,
        &objects,
        owner_ends,
        shape36,
        (slots, share),
        Keys {
            principals: &principals,
            entries: &entries,
            epoch: 1,
            put: &[],
        },
    );
    crate::net::arm22::ACTOR.set(0);
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net: Rc::clone(&nets[0]),
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut many = Many50 {
        pump: &mut pump,
        nets,
        client_ticks: 0,
        trace: 0,
    };
    let mut clients: Vec<Client<'_, LinkEnd<'_>>> = Vec::with_capacity(count);
    for (p, end) in client_ends.into_iter().enumerate() {
        let memory = ClientMemory {
            receive: &pools[p],
            releases: &releases[p],
            requests: RequestTable::new(share, 1, share),
            sources: Box::default(),
            routes: crate::net::client_tests::routes(),
        };
        let mut config = client_config(0);
        config.principal = principals[p];
        config.caps.slots = share;
        config.fetch.boxes = 4 * window * share;
        let mut client = Client::initialize(config, memory, end, &[entries[p]], 1, &mut EngineBudget::new(1 << 26))
            .expect("a client");
        let opening = many.pump.turn * TURN_US;
        client.session(opening);
        clients.push(client);
        while clients[p].state() != SessionState::Active {
            assert!(many.pump.turn * TURN_US - opening < PATIENCE_US, "session {p} opened");
            many.turn(&mut clients);
        }
    }
    println!(
        "PAIRPROF50 hit={}+{} clients={count} flight={flight} keys={keys} stagger={stagger} slots={slots} share={share} shape={}:{}:{}:{} window={window} batch={batch} gets={gets} warm={warm}",
        RECORDS[hit].0, RECORDS[hit].1, shape36.ops, shape36.commands, shape36.buffer, shape36.depth,
    );
    let events = arm50::open_events();
    let mut flights: Vec<Vec<Flight50>> = (0..count).map(|_| Vec::new()).collect();
    // The turn from which each client may admit its next GET.
    let mut ready = vec![0u64; count];
    let (mut issued, mut done) = (0u64, 0u64);
    for round in 0..passes * forms.len() as u64 {
        let pass = round / forms.len() as u64;
        let form = forms[((round + pass) % forms.len() as u64) as usize];
        arm50::set_form(form);
        let begun = many.pump.turn;
        // The GETs behind the counted span keep every client in its loop to the span's end.
        let goal = issued + warm + gets + 8 * total as u64;
        let (from_done, mut counted_from, mut printed) = (done, None, false);
        let mut marks = [0u64; 8];
        let mut span = [0u64; 8];
        loop {
            let now = many.pump.turn * TURN_US;
            let age = many.pump.turn - begun;
            for (p, client) in clients.iter_mut().enumerate() {
                if p >= active || age < (p as u64 % stagger) * step || many.pump.turn < ready[p] {
                    continue;
                }
                while flights[p].len() < flight && issued < goal {
                    let wanted = key(32 + (issued as usize % keys) as u8);
                    let id = client
                        .get(wanted, 64, BODY_CAP as u32, now, SIM_WAIT_US)
                        .expect("a GET slot");
                    flights[p].push(Flight50 { id, taken: 0, exact: true, decided: false });
                    issued += 1;
                }
            }
            many.turn(&mut clients);
            for (p, client) in clients.iter_mut().enumerate() {
                let mut at = 0;
                while at < flights[p].len() {
                    let flight = &mut flights[p][at];
                    if !flight.decided {
                        while let Some(fragment) = client.take(flight.id) {
                            let bytes = fragment.bytes();
                            flight.exact &= expected
                                .get(flight.taken..flight.taken + bytes.len())
                                .is_some_and(|want| crate::net::arm27::equal(want, bytes));
                            flight.taken += bytes.len();
                        }
                        if let Some(outcome) = client.outcome(flight.id) {
                            assert_eq!(outcome, Outcome::Complete, "the GET is a hit");
                            assert!(flight.exact && flight.taken == expected.len(), "a hit's bytes are its record");
                            flight.decided = true;
                            done += 1;
                        }
                    }
                    if flights[p][at].decided && client.retire(flights[p][at].id) {
                        flights[p].swap_remove(at);
                        if think != 0 {
                            ready[p] = many.pump.turn + draw.next_u64() % (think + 1);
                        } else if fixed != 0 {
                            ready[p] = many.pump.turn + fixed;
                        }
                    } else {
                        at += 1;
                    }
                }
            }
            let reads = many.pump.control.accepted(crate::storage::Operation::Read) as u64;
            let now_marks = [
                arm13::OWNER_TICKS.get(),
                arm13::OWNER_POLLS.get(),
                many.client_ticks,
                many.pump.turn,
                many.pump.owner.report().received,
                many.pump.owner.report().sent,
                reads,
                done,
            ];
            if counted_from.is_none() && done - from_done >= warm {
                counted_from = Some(done);
                marks = now_marks;
                let _ = arm50::take_owner();
                let _ = arm50::take_counts();
                if pass + 1 == passes {
                    many.trace = var("TRACE50", 0);
                }
            }
            if let Some(start) = counted_from
                && !printed
                && done - start >= gets
            {
                for at in 0..8 {
                    span[at] = now_marks[at] - marks[at];
                }
                printed = true;
                let tags = arm50::take_owner();
                let counts = arm50::take_counts();
                let n = span[7] as f64;
                println!(
                    "PAIRPROF50 pass={pass} form={form} hits={} owner_ns={:.1} owner_polls={:.4} clients_ns={:.1} turns={:.4} received={:.4} sent={:.4} reads={:.4} tags1={:.4} tags2={:.4} tags3={:.4} tags4={:.4} events={}",
                    span[7],
                    span[0] as f64 / n,
                    span[1] as f64 / n,
                    span[2] as f64 / n,
                    span[3] as f64 / n,
                    span[4] as f64 / n,
                    span[5] as f64 / n,
                    span[6] as f64 / n,
                    tags[1] as f64 / n,
                    tags[2] as f64 / n,
                    tags[3] as f64 / n,
                    tags[4] as f64 / n,
                    counts[..events].iter().map(|count| format!("{:.2}", *count as f64 / n)).collect::<Vec<_>>().join("/"),
                );
            }
            if issued >= goal && flights.iter().all(Vec::is_empty) {
                break;
            }
        }
        // Eight quiet turns between the passes, so every link is empty before the next begins.
        for _ in 0..8 {
            many.turn(&mut clients);
        }
    }
    drop(clients);
}

/// The owner's thread of the loop of bet 52: the owner over one link a client and its disk, polled until `stop`.
fn owner52(shared: &Arc<crate::net::arm52::Shared>, conf: crate::net::arm52::Conf) {
    use crate::net::arm13::OWNER_TICKS;
    use crate::net::{arm8, arm13, arm47, arm52};
    use std::sync::atomic::Ordering;
    arm52::pin(conf.owner_cpu);
    crate::net::arm26::from_env();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    crate::net::arm50::set_form(arm52::number("FORM52", 0));
    let (count, flight, hit, keys) = (conf.clients, conf.flight, conf.hit, conf.keys);
    let share = (flight as u32).max(2);
    let slots = (count as u32 * share).max(4);
    let expected = record(hit);
    let objects: Vec<_> = (0..keys)
        .map(|k| (key(32 + k as u8), RECORDS[hit].1, expected.as_slice()))
        .collect();
    let shape36 = crate::net::arm36::shape();
    assert!(shape36.set && shape36.ops >= slots, "SHAPE36 names at least {slots} read operations");
    let storage = crate::storage::owner_fixture::heap_storage_limited_on(
        arm52::number("PAYLOAD50", SIM_PAYLOAD as u64) as usize,
        BODY_CAP,
        keys.max(8),
        2 * slots as usize + 16,
    );
    let buffers = crate::storage::volume_fixture::pools_with(
        TestPlatform::heap(4096),
        ((2 * slots).max(16), shape36.buffer),
        (9, shape36.buffer),
        crate::storage::owner_fixture::HARDWARE_UNIT,
        0,
    );
    let batch = crate::net::arm36::batch();
    let receive = crate::net::packet::test_pool(64 + 4 * batch, batch).unwrap();
    let principals: Vec<u32> = (0..count).map(|p| 0x1000_0000 + p as u32).collect();
    let key_bytes: Vec<[u8; 32]> = (0..count).map(key52).collect();
    let entries: Vec<crate::net::KeyEntry<'_>> = principals
        .iter()
        .zip(&key_bytes)
        .map(|(&principal, key)| crate::net::KeyEntry { principal, key })
        .collect();
    let faults = [Faults::default(); 2];
    let (mut owner_ends, mut nets, mut spare) = (Vec::new(), Vec::new(), Vec::new());
    for p in 0..count {
        let (client_end, owner_end, net) = network(64.max(16 * share as usize), 8384, SESSION + p as u64, faults);
        spare.push(client_end);
        owner_ends.push(owner_end);
        nets.push(net);
    }
    crate::net::arm22::ACTOR.set(1);
    let (mut owner, control) = crate::net::owner_tests::start50(
        &storage,
        &buffers,
        &receive,
        &objects,
        owner_ends,
        shape36,
        (slots, share),
        Keys {
            principals: &principals,
            entries: &entries,
            epoch: 1,
            put: &[],
        },
    );
    crate::net::arm22::ACTOR.set(0);
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net: Rc::clone(&nets[0]),
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut disk = arm47::Disk::default();
    let mut sums = arm52::Sums::default();
    let mut seen = 0;
    shared.up.store(true, Ordering::Release);
    let mut last_end = arm8::ticks();
    while !shared.stop.load(Ordering::Relaxed) {
        let phase = shared.phase.0.load(Ordering::Relaxed);
        if phase != seen {
            if phase & 1 == 1 {
                arm8::reset();
                arm13::reset();
                sums = arm52::Sums::default();
                sums.from = arm8::ticks();
            } else {
                sums.span = arm8::ticks() - sums.from;
                arm52::hand_over(shared, 0, &sums);
            }
            seen = phase;
            shared.seen[0].0.store(phase, Ordering::Release);
            last_end = arm8::ticks();
        }
        let now = arm8::ticks();
        let ended = disk.ended(now);
        let mut landed = false;
        if ended != 0 {
            pump.control.tick(ended);
            landed = true;
            sums.landed += u64::from(landed);
        }
        let before = pump.control.accepted(crate::storage::Operation::Read) + pump.control.accepted(crate::storage::Operation::Write);
        for (p, net) in nets.iter().enumerate() {
            let mut net = net.borrow_mut();
            net.advance(pump.turn);
            while shared.to_owner[p].pop(now, &mut |bytes| net.inject22(1, bytes)) {}
        }
        let received = pump.owner.report().received;
        let inside = arm47::inside();
        let ticks = OWNER_TICKS.get();
        let micros = (now - shared.zero) / 1000;
        sums.between += arm8::ticks() - last_end;
        pump.poll26(micros, landed);
        let end = arm8::ticks();
        let ticks = OWNER_TICKS.get() - ticks;
        let mut sent = 0;
        for (p, net) in nets.iter().enumerate() {
            sent += net
                .borrow_mut()
                .drain47(0, |bytes| shared.to_client[p].push(end + conf.delay, bytes, &shared.stop));
        }
        let after = pump.control.accepted(crate::storage::Operation::Read) + pump.control.accepted(crate::storage::Operation::Write);
        let submitted = (after - before) as usize;
        disk.submitted(submitted, end, conf.disk);
        sums.commands += submitted as u64;
        let received = pump.owner.report().received - received;
        let busy = landed || received != 0 || sent != 0 || after != before;
        sums.book(busy, ticks, inside, received, sent);
        pump.turn += 1;
        last_end = end;
    }
    println!(
        "PAIRPROF71R get_frames={} get_datagrams={} windows_prepared={} window_gets={} window_tags={} received={}",
        pump.owner.report().get_frames,
        pump.owner.report().get_datagrams,
        pump.owner.windows().prepared,
        pump.owner.windows().gets,
        crate::net::owner::WINDOW_TAGS.get(),
        pump.owner.report().received,
    );
    drop(spare);
}

fn key52(p: usize) -> [u8; 32] {
    let mut bytes = [0x6B; 32];
    bytes[..8].copy_from_slice(&(p as u64 + 1).to_le_bytes());
    bytes
}

/// One GET in flight of a client of bet 52.
struct Flight52 {
    id: RequestId,
    taken: usize,
    exact: bool,
    decided: bool,
    from: u64,
}

/// One client's link, rings and sums.
struct End52<'m, 'x> {
    net: Rc<RefCell<Net<'m>>>,
    shared: &'x crate::net::arm52::Shared,
    conf: crate::net::arm52::Conf,
    p: usize,
    turn: u64,
    sums: crate::net::arm52::Sums,
    last_end: u64,
}

impl<'m> End52<'m, '_> {
    /// Moves the arrived datagrams into the link, polls the client once, timed, and moves its sends out.
    fn poll(&mut self, client: &mut Client<'m, LinkEnd<'m>>) {
        use crate::net::arm13::{CLIENT_POLLS, CLIENT_TICKS, polled};
        use crate::net::{arm8, arm47};
        let now = arm8::ticks();
        let mut received = 0;
        {
            let mut net = self.net.borrow_mut();
            net.advance(self.turn);
            while self.shared.to_client[self.p].pop(now, &mut |bytes| net.inject22(0, bytes)) {
                received += 1;
            }
        }
        let inside = arm47::inside();
        let before = CLIENT_TICKS.get();
        let from = arm8::ticks();
        self.sums.between += from - self.last_end;
        client_poll29(client, (now - self.shared.zero) / 1000, 0);
        polled(&CLIENT_TICKS, &CLIENT_POLLS, from);
        let end = arm8::ticks();
        let ticks = CLIENT_TICKS.get() - before;
        let (shared, p, delay) = (self.shared, self.p, self.conf.delay);
        let sent = self
            .net
            .borrow_mut()
            .drain47(1, |bytes| shared.to_owner[p].push(end + delay, bytes, &shared.stop));
        self.sums.book(received != 0 || sent != 0, ticks, inside, received, sent);
        self.turn += 1;
        self.last_end = end;
    }
}

/// Client `p`'s thread of the loop of bet 52: a closed loop of `flight` GETs with a think time, every GET a
/// hit whose bytes are compared.
fn client52(p: usize, shared: &Arc<crate::net::arm52::Shared>, conf: crate::net::arm52::Conf) {
    use crate::net::{arm8, arm13, arm52};
    use std::sync::atomic::Ordering;
    arm52::pin(conf.client_cpu + p);
    crate::net::arm26::from_env();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let (flight, hit, keys) = (conf.flight, conf.hit, conf.keys);
    let share = (flight as u32).max(2);
    let expected = record(hit);
    let (window, batch) = (crate::net::arm36::window(), crate::net::arm36::batch());
    let pool = crate::net::packet::test_pool(4 * window * share + 16 + batch, batch).unwrap();
    let releases = Releases::new(4 * share, &mut EngineBudget::new(1 << 20)).unwrap();
    let principal = 0x1000_0000 + p as u32;
    let key_bytes = key52(p);
    let entry = crate::net::KeyEntry { principal, key: &key_bytes };
    let (client_end, _owner_end, net) =
        network(64.max(16 * share as usize), 8384, SESSION + p as u64, [Faults::default(); 2]);
    while !shared.up.load(Ordering::Acquire) {
        std::hint::spin_loop();
    }
    let memory = ClientMemory {
        receive: &pool,
        releases: &releases,
        requests: RequestTable::new(share, 1, share),
        sources: Box::default(),
        routes: crate::net::client_tests::routes(),
    };
    let mut config = client_config(0);
    config.principal = principal;
    config.caps.slots = share;
    config.fetch.boxes = 4 * window * share;
    let mut client = Client::initialize(config, memory, client_end, &[entry], 1, &mut EngineBudget::new(1 << 26))
        .expect("a client");
    let mut end = End52 {
        net: Rc::clone(&net),
        shared,
        conf,
        p,
        turn: 0,
        sums: arm52::Sums::default(),
        last_end: arm8::ticks(),
    };
    let opening = (arm8::ticks() - shared.zero) / 1000;
    client.session(opening);
    while client.state() != SessionState::Active {
        assert!((arm8::ticks() - shared.zero) / 1000 - opening < 20_000_000, "session {p} opened");
        end.poll(&mut client);
    }
    shared.active.fetch_add(1, Ordering::Release);
    let mut flights: Vec<Flight52> = Vec::new();
    let mut draw = SplitMix64::new(0x52 + p as u64);
    let (mut ready, mut issued, mut seen, mut counting) = (0_u64, 0_u64, 0_u64, false);
    let mut times: Vec<u32> = Vec::with_capacity(1 << 20);
    loop {
        let phase = shared.phase.0.load(Ordering::Relaxed);
        if phase != seen {
            if phase & 1 == 1 {
                arm8::reset();
                arm13::reset();
                end.sums = arm52::Sums::default();
                end.sums.from = arm8::ticks();
                times.clear();
            } else {
                end.sums.span = arm8::ticks() - end.sums.from;
                arm52::hand_over(shared, 1 + p, &end.sums);
                *shared.times[p].lock().unwrap() = std::mem::replace(&mut times, Vec::with_capacity(1 << 20));
            }
            counting = phase & 1 == 1;
            seen = phase;
            shared.seen[1 + p].0.store(phase, Ordering::Release);
            end.last_end = arm8::ticks();
        }
        let closing = shared.closing.load(Ordering::Relaxed);
        if closing && flights.is_empty() {
            break;
        }
        let now = arm8::ticks();
        if !closing && p < conf.active && now >= ready {
            while flights.len() < flight {
                let wanted = key(32 + ((p + issued as usize * conf.clients) % keys) as u8);
                let id = client
                    .get(wanted, 64, BODY_CAP as u32, (now - shared.zero) / 1000, SIM_WAIT_US)
                    .expect("a GET slot");
                flights.push(Flight52 { id, taken: 0, exact: true, decided: false, from: now });
                issued += 1;
            }
        }
        end.poll(&mut client);
        let mut at = 0;
        while at < flights.len() {
            let flight = &mut flights[at];
            if !flight.decided {
                while let Some(fragment) = client.take(flight.id) {
                    let bytes = fragment.bytes();
                    flight.exact &= expected
                        .get(flight.taken..flight.taken + bytes.len())
                        .is_some_and(|want| crate::net::arm27::equal(want, bytes));
                    flight.taken += bytes.len();
                }
                if let Some(outcome) = client.outcome(flight.id) {
                    assert_eq!(outcome, Outcome::Complete, "the GET is a hit");
                    assert!(flight.exact && flight.taken == expected.len(), "a hit's bytes are its record");
                    flight.decided = true;
                    end.sums.hits += 1;
                    if counting {
                        times.push((arm8::ticks() - flight.from).min(u64::from(u32::MAX)) as u32);
                    }
                }
            }
            if flights[at].decided && client.retire(flights[at].id) {
                flights.swap_remove(at);
                if conf.think != 0 {
                    let think = if conf.drawn { draw.next_u64() % (2 * conf.think + 1) } else { conf.think };
                    ready = arm8::ticks() + think;
                }
            } else {
                at += 1;
            }
        }
    }
    let until = arm8::ticks() + 2_000_000;
    while arm8::ticks() < until {
        end.poll(&mut client);
    }
    drop(client);
    shared.done.fetch_add(1, Ordering::Release);
}

/// The loop of bet 52: the owner on a thread of its own and every client on a thread of its own, counted
/// over windows of real time.
pub(crate) fn pairprof52_cores(conf: crate::net::arm52::Conf) {
    use crate::net::arm52;
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    let shared = arm52::shared(&conf);
    std::thread::scope(|scope| {
        let owner = std::thread::Builder::new()
            .name("owner52".into())
            .stack_size(64 << 20)
            .spawn_scoped(scope, || owner52(&shared, conf))
            .expect("the owner's thread");
        let clients: Vec<_> = (0..conf.clients)
            .map(|p| {
                let shared = &shared;
                std::thread::Builder::new()
                    .name(format!("client52-{p}"))
                    .stack_size(64 << 20)
                    .spawn_scoped(scope, move || client52(p, shared, conf))
                    .expect("a client's thread")
            })
            .collect();
        let alive = || !owner.is_finished() && clients.iter().all(|client| !client.is_finished());
        let patience = Instant::now();
        while shared.active.load(Ordering::Acquire) != conf.clients {
            assert!(patience.elapsed() < Duration::from_secs(30) && alive(), "every session opened");
            std::thread::sleep(Duration::from_millis(1));
        }
        println!(
            "PAIRPROF52 hit={}+{} clients={} flight={} keys={} delay={} disk={} think={} drawn={} cpus={}:{} warm_ms={} window_ms={} batch={}",
            RECORDS[conf.hit].0, RECORDS[conf.hit].1, conf.clients, conf.flight, conf.keys, conf.delay, conf.disk,
            conf.think, conf.drawn, conf.owner_cpu, conf.client_cpu, conf.warm_ms, conf.window_ms,
            crate::net::arm36::batch(),
        );
        for pass in 0..conf.passes {
            std::thread::sleep(Duration::from_millis(conf.warm_ms));
            assert!(alive(), "a thread ended ahead of the window");
            arm52::step(&shared);
            std::thread::sleep(Duration::from_millis(conf.window_ms));
            arm52::step(&shared);
            let o = arm52::taken(&shared, 0);
            let mut c = [0_u64; arm52::FIGURES];
            let mut times: Vec<u32> = Vec::new();
            let mut by_client: Vec<String> = Vec::new();
            for p in 0..conf.clients {
                let words = arm52::taken(&shared, 1 + p);
                by_client.push(words[11].to_string());
                for (at, word) in words.iter().enumerate() {
                    c[at] = if at == 13 { c[at].max(*word) } else { c[at] + word };
                }
                times.append(&mut shared.times[p].lock().unwrap());
            }
            times.sort_unstable();
            let hits = c[11].max(1) as f64;
            let at = |share: f64| times.get(((times.len() as f64 * share) as usize).min(times.len().saturating_sub(1))).copied().unwrap_or(0);
            let mean = times.iter().map(|&time| f64::from(time)).sum::<f64>() / times.len().max(1) as f64;
            let each = |sum: u64, count: u64| if count == 0 { 0.0 } else { sum as f64 / count as f64 };
            println!(
                "PAIRPROF52 pass={pass} hits={} hits_per_s={:.0} owner_ns={:.1} owner_raw_ns={:.1} owner_copy_ns={:.1} owner_busy_polls={:.4} owner_quiet_polls={:.3} owner_quiet_ns={:.1} owner_between_ns={:.1} owner_busy_share={:.4} owner_quiet_share={:.4} owner_between_share={:.4} received={:.4} sent={:.4} acks={:.4} taken_a_poll={:.3} most={} commands={:.4} landed={:.4} clients_ns={:.1} clients_raw_ns={:.1} clients_busy_polls={:.4} clients_quiet_ns={:.1} clients_busy_share={:.4} clients_between_ns={:.1} time_mean={:.0} time_p50={} time_p90={} time_p99={} time_p999={} time_max={} by_client={}",
                c[11],
                c[11] as f64 * 1e9 / o[10].max(1) as f64,
                (o[1] - o[2] - o[3]) as f64 / hits,
                o[1] as f64 / hits,
                (o[2] + o[3]) as f64 / hits,
                o[0] as f64 / hits,
                o[4] as f64 / hits,
                each(o[5], o[4]),
                o[8] as f64 / hits,
                o[1] as f64 / o[10].max(1) as f64,
                o[5] as f64 / o[10].max(1) as f64,
                o[8] as f64 / o[10].max(1) as f64,
                o[6] as f64 / hits,
                o[7] as f64 / hits,
                (o[6] as f64 - hits) / hits,
                each(o[6], o[12]),
                o[13],
                o[9] as f64 / hits,
                o[14] as f64 / hits,
                (c[1] - c[2] - c[3]) as f64 / hits,
                c[1] as f64 / hits,
                c[0] as f64 / hits,
                each(c[5], c[4]),
                c[1] as f64 / c[10].max(1) as f64,
                c[8] as f64 / hits,
                mean, at(0.5), at(0.9), at(0.99), at(0.999), times.last().copied().unwrap_or(0), by_client.join("/"),
            );
        }
        shared.closing.store(true, Ordering::Release);
        let patience = Instant::now();
        while shared.done.load(Ordering::Acquire) != conf.clients {
            assert!(patience.elapsed() < Duration::from_secs(30), "every client closed");
            std::thread::sleep(Duration::from_millis(1));
        }
        shared.stop.store(true, Ordering::Release);
        owner.join().expect("the owner's thread ended");
        for client in clients {
            client.join().expect("a client's thread ended");
        }
    });
}

const ROW64: usize = 13;

pub(crate) fn pairprof64_loop() {
    use crate::net::{arm13, arm64};
    let var = |name: &str, default: u64| arm64::number(name).unwrap_or(default);
    let hit = var("HIT64", 0) as usize;
    let (fill_body, fill_metadata) = (var("FILL64", 8_192) as usize, var("FILLMETA64", 48) as usize);
    let (k, tail) = (1usize, 8u64);
    let (gets, warm) = (var("GETS64", 20_000), var("WARM64", 2_000));
    let every = var("EVERY64", 1);
    let keys = var("KEYS64", 1);
    let hold = var("HOLD64", 0);
    let count = var("COUNT64", 0) == 1;
    crate::net::arm26::from_env();
    crate::net::arm27::from_env();
    crate::net::arm29::from_env();
    let published: Vec<_> = (0..RECORDS.len()).map(|n| (n, record(n))).collect();
    let storage = heap_storage_on(var("PAYLOAD49", SIM_PAYLOAD as u64) as usize, BODY_CAP);
    let shape36 = crate::net::arm36::shape();
    let buffers = if shape36.set {
        crate::storage::volume_fixture::pools_with(
            TestPlatform::heap(4096),
            (16, shape36.buffer),
            (9, shape36.buffer),
            crate::storage::owner_fixture::HARDWARE_UNIT,
            0,
        )
    } else {
        arena_on(TestPlatform::heap(4096), 16, 8)
    };
    let sourced = arena_on(TestPlatform::heap(4096), SOURCES, 1);
    let pool36 = || {
        let window = crate::net::arm36::window();
        let batch = crate::net::arm36::batch();
        if window == 4 && batch == 8 {
            pool()
        } else {
            crate::net::packet::test_pool(4 * window + 16 + batch, batch).unwrap()
        }
    };
    let (receive, reader_pool, writer_pool) = (pool36(), pool36(), pool36());
    let mut budget = EngineBudget::new(1 << 20);
    let releases = [
        Releases::new(4, &mut budget).unwrap(),
        Releases::new(4, &mut budget).unwrap(),
    ];
    let objects: Vec<_> = published
        .iter()
        .map(|(n, bytes)| (key(*n as u8 + 1), RECORDS[*n].1, bytes.as_slice()))
        .collect();
    let faults = [Faults::default(); 2];
    let (reader_end, reader_owner, reader_net) = network(64, 8384, SESSION, faults);
    let (writer_end, writer_owner, writer_net) = network(64, 8384, SESSION + 1, faults);
    crate::net::arm22::ACTOR.set(1);
    let ends = vec![reader_owner, writer_owner];
    let (mut owner, control) = if crate::net::arm36::departs() {
        crate::net::owner_tests::start36(&storage, &buffers, &receive, &objects, ends, shape36)
    } else {
        start(&storage, &buffers, &receive, &objects, ends)
    };
    crate::net::arm22::ACTOR.set(0);
    let sources = crate::net::memory::sources(&sourced, SOURCES, &mut budget).unwrap();
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net: Rc::clone(&writer_net),
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let mut writer = client(1, &writer_pool, &releases[1], sources, writer_end, &mut pump)
        .map_err(|_| "no session")
        .expect("the writing client's session opened");
    pump.net = Rc::clone(&reader_net);
    let mut reader = client(0, &reader_pool, &releases[0], Box::default(), reader_end, &mut pump)
        .map_err(|_| "no session")
        .expect("the reading client's session opened");
    let mut duo = Duo49 {
        pump: &mut pump,
        nets: [reader_net, writer_net],
        writer_ticks: 0,
        by_turn: [[0; 3]; 40],
        offset: 0,
        by_offset: vec![[0; 4]; 4 * k + tail as usize + 1],
        trace: 0,
        fill: Fill49 {
            stage: Stage49::Idle,
            object: payload(fill_metadata + fill_body, 0x4949),
            metadata: fill_metadata as u32,
            body: fill_body as u32,
            version: 0,
            key: PUT_KEY,
        },
    };
    let expected = record(hit);
    let object = duo.fill.object.clone();
    let _ = &object;
    if count {
        arm64::open_counter();
    }
    let hit_key = key(hit as u8 + 1);
    let mut rows: Vec<u64> = Vec::with_capacity(gets as usize * ROW64);
    let mut begun = 0u64;
    println!(
        "PAIRPROF64 hit={}+{} fill={fill_body}+{fill_metadata} gets={gets} warm={warm} every={every} keys={keys} hold={hold} count={count} minimum={} work={}",
        RECORDS[hit].0,
        RECORDS[hit].1,
        storage.maintain_minimum(),
        arm64::work(1 << 12),
    );
    for n in 0..warm + gets {
        if n == warm {
            arm13::reset();
            arm64::log_start(var("CALLLOG64", 400_000) as usize);
            duo.trace = var("TRACE64", 0);
        }
        arm64::TAG.set(n);
        if hold != 0 {
            arm64::HOLD.set(n % (2 * hold) < hold);
        }
        let filling = every != 0 && n % every == 0 && (hold == 0 || arm64::HOLD.get());
        if filling && matches!(duo.fill.stage, Stage49::Idle) {
            duo.fill.key = if keys <= 1 { PUT_KEY } else { 20 + (begun % keys) as u8 };
            duo.fill.begin(&mut writer, duo.pump.turn * TURN_US);
            begun += 1;
        }
        let in_flight = !matches!(duo.fill.stage, Stage49::Idle);
        let before = arm64::marks();
        let spent = duo.hit(&mut reader, &mut writer, hit_key, &expected);
        let after = arm64::marks();
        if n >= warm {
            rows.extend_from_slice(&[
                n,
                spent[0],
                spent[1],
                spent[2],
                spent[3],
                after[0] - before[0],
                after[1] - before[1],
                after[2] - before[2],
                after[3] - before[3],
                after[4] - before[4],
                u64::from(in_flight),
                u64::from(arm64::HOLD.get()),
                begun,
            ]);
        }
    }
    arm64::HOLD.set(false);
    while duo.fill.step(&mut writer) {
        duo.turn(&mut reader, &mut writer);
    }
    let mean = |field: usize| {
        rows.chunks_exact(ROW64).map(|row| row[field]).sum::<u64>() as f64 / gets.max(1) as f64
    };
    let totals = storage.maintain_totals();
    let report = duo.pump.owner.report();
    println!(
        "PAIRPROF64S owner_ns={:.1} reader_ns={:.1} writer_ns={:.1} turns={:.3} maintain_ns={:.1} calls={:.3} working={:.3} steps={:.1} put_off={:.3} beside={:.3} fills={begun} evicted={} expired={} short={} maintained={} refused={}",
        mean(1),
        mean(2),
        mean(3),
        mean(4),
        mean(5),
        mean(6),
        mean(7),
        mean(8),
        mean(9),
        mean(10),
        totals.evicted,
        totals.expired,
        totals.short_stages,
        report.maintained,
        report.maintenance_refused,
    );
    if let Ok(path) = std::env::var("OUT64") {
        crate::net::arm63::write_rows(&path, &rows, ROW64);
        arm64::log_write(&format!("{path}.calls"));
    }
    drop(reader);
    drop(writer);
}
