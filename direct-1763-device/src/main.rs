//! Runs one comparison arm on the named shared EBS volume under its release owner lock.

mod device;
mod plan;
mod store;
mod work;

use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kestrike::bind::{DeviceKind, Host, Imds, OwnerLock};
use kestrike::failover::bounds::Bounds;
use kestrike::failover::identity::{Incarnation, Key};
use kestrike::failover::records::{Layout, NamedCheckpoint, ROOT_UNITS, VolumeId, delta_blocks};
use kestrike::failover::retire::Target;
use kestrike::failover::serving::Machine;
use kestrike::native::{
    ArenaRegistration, DmaPolicy, EnvConfig, Environment, PciAddress, Supervisor, Watchdog,
};
use kestrike::storage::checkpoint::{PossiblyNamed, SuffixBounds, SuffixLimits, open_suffix};
use kestrike::storage::device::connect::{self, ConnectError};
use kestrike::storage::*;
use serde_json::{Value, json};
use sha2::Digest;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn request_stop(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

fn interrupted() -> bool {
    STOP.load(Ordering::Relaxed)
}

const PATIENCE: Duration = Duration::from_secs(30);
const SPDK: SpdkConfig = SpdkConfig {
    queue_depth: plan::QUEUE_DEPTH,
    timeout_io_us: 30_000_000,
    timeout_admin_us: 30_000_000,
};
const BLOCKED: &str = "The release comparison of acknowledged fill and verified hit after checkpoint publication with the mutation log open is blocked, not measured: the release driver cannot write and verify the staged checkpoint units through the public interface, and opening the log over a record that names an unwritten checkpoint does not measure that state.";

type Attached<'s, 'a, 'd> = Volume<'s, 'a, LinuxPlatform, device::Device<'d, 'a>>;

struct Args {
    state: PathBuf,
    bdf: String,
    volume: VolumeId,
    end: String,
    arm: String,
    rounds: u64,
    seed: u64,
    core: u32,
    incarnation: Incarnation,
    output: PathBuf,
}

impl Args {
    fn parse() -> Result<Self, String> {
        let [state, bdf, volume, end, arm, rounds, seed, core, incarnation, output]: [String; 10] =
            std::env::args().skip(1).collect::<Vec<_>>().try_into().map_err(|_| {
                "usage: direct-1763-device STATE BDF VOLUME A|B1|B2 unlogged|log-open ROUNDS SEED CORE INCARNATION OUTPUT"
            })?;
        if !matches!(end.as_str(), "A" | "B1" | "B2")
            || !matches!(arm.as_str(), "unlogged" | "log-open")
        {
            return Err("end or arm is outside the comparison".into());
        }
        let rounds = rounds.parse().map_err(debug)?;
        if !matches!(rounds, 10 | 1200) {
            return Err("rounds must be 10 or 1200".into());
        }
        let state = PathBuf::from(state);
        if !state.is_absolute()
            || state.canonicalize().map_err(debug)? != state
            || state.starts_with("/run")
        {
            return Err("state must be a canonical persistent directory".into());
        }
        Ok(Self {
            state,
            bdf,
            volume: VolumeId::new(&volume).ok_or("volume ID")?,
            end,
            arm,
            rounds,
            seed: seed.parse().map_err(debug)?,
            core: core.parse().map_err(debug)?,
            incarnation: Incarnation::new(incarnation.parse().map_err(debug)?).map_err(debug)?,
            output: output.into(),
        })
    }
}

fn debug(value: impl std::fmt::Debug) -> String {
    format!("{value:?}")
}
pub(crate) fn nanos(start: Instant) -> u64 {
    start.elapsed().as_nanos().try_into().unwrap_or(u64::MAX)
}

fn pci(bdf: &str) -> Result<PciAddress, String> {
    let pieces: Vec<_> = bdf.split([':', '.']).collect();
    let [domain, bus, device, function]: [&str; 4] =
        pieces.try_into().map_err(|_| "PCI address")?;
    let number = |value| u8::from_str_radix(value, 16).map_err(debug);
    Ok(PciAddress {
        domain: u32::from_str_radix(domain, 16).map_err(debug)?,
        bus: number(bus)?,
        device: number(device)?,
        function: number(function)?,
    })
}

fn env_u64(name: &str) -> Result<u64, String> {
    std::env::var(name)
        .map_err(debug)?
        .parse()
        .map_err(|error| format!("{name}: {error}"))
}

fn bounds() -> Result<(ReservationLimits, Bounds), String> {
    let rows = u32::try_from(env_u64("KESTRIKE_N_REG")?).map_err(debug)?;
    let deadline = env_u64("KESTRIKE_T_REPORT")?;
    let limits =
        ReservationLimits::new(rows, 2, deadline, env_u64("KESTRIKE_T_PA")?).map_err(debug)?;
    if limits.report_bytes() > plan::BUFFER {
        return Err("Extended Report exceeds the arena buffer".into());
    }
    let bounds = Bounds::new(
        rows,
        u32::try_from(env_u64("KESTRIKE_N_RETRY")?).map_err(debug)?,
        env_u64("KESTRIKE_SERVING_WINDOW_US")?,
        deadline,
        env_u64("KESTRIKE_REPORT_PERIOD_US")?,
        env_u64("KESTRIKE_CLOCK_ERROR_US")?,
    )
    .map_err(debug)?;
    Ok((limits, bounds))
}

struct Retain;
impl Supervisor for Retain {
    fn contain(&self) {
        hold("teardown watchdog expired");
    }
}
fn hold(reason: &str) -> ! {
    let _ = writeln!(
        std::io::stderr().lock(),
        "HOLD: {reason}; leave this controller and process in custody"
    );
    loop {
        std::thread::park();
    }
}

fn stop_volume<'d>(mut volume: Attached<'_, '_, 'd>) -> SpdkDisk<'d> {
    let start = Instant::now();
    loop {
        match volume.release_driver() {
            Ok((_, device)) => return device.spdk,
            Err(kept) => volume = kept.0,
        }
        if start.elapsed() >= PATIENCE {
            hold("volume stop stayed unproven");
        }
    }
}

fn drain(storage: &mut Storage<LinuxPlatform>) -> Result<(), String> {
    storage.close();
    for _ in 0..64 {
        let progress = storage
            .close_service(&mut WorkBudget::new(1 << 20))
            .map_err(debug)?;
        if progress.complete && progress.blockers == Default::default() {
            break;
        }
    }
    for _ in 0..64 {
        match storage
            .finalize(&mut WorkBudget::new(1 << 20))
            .map_err(debug)?
        {
            Finalization::Drained => return Ok(()),
            Finalization::Closing(progress) if progress.retained == 0 => {}
            outcome => return Err(format!("storage finalize: {outcome:?}")),
        }
    }
    Err("storage did not drain".into())
}

fn bootstrap(
    storage: &Storage<LinuxPlatform>,
    volume: &mut Attached<'_, '_, '_>,
    witness: &device::Witness,
    clock: Instant,
) -> Result<String, String> {
    let start = Instant::now();
    let mut out = Vec::with_capacity(16);
    let mut formatted = false;
    while start.elapsed() < PATIENCE && !interrupted() {
        volume.poll_storage(nanos(clock), &mut out);
        out.clear();
        if let Some(error) = witness.error.borrow().as_ref() {
            return Err(error.clone());
        }
        match (volume.metadata_outcome(), volume.readiness()) {
            (MetadataOutcome::Unformatted, _)
                if !formatted && witness.zero_writes.get() == ROOT_UNITS =>
            {
                volume.format().map_err(debug)?;
                formatted = true;
            }
            (MetadataOutcome::Bootstrapping, _) if !volume.is_lost() => {}
            (MetadataOutcome::Open, Readiness::Loaded) if formatted => {
                volume
                    .begin_replay(storage.feed_contract(), 0)
                    .map_err(debug)?;
            }
            (MetadataOutcome::Open, Readiness::Live) if formatted => {
                let [a, b] = witness.formats.get();
                if a != b || a == [0; 16] {
                    return Err("root format IDs disagree".into());
                }
                return Ok(hex(&a));
            }
            (outcome, state) => return Err(format!("bootstrap: {outcome:?} {state:?}")),
        }
    }
    Err(format!(
        "bootstrap timeout: {:?}",
        volume.metadata_outcome()
    ))
}

/// The gate passed when Register, Acquire and Extended Report each reached a successful terminal before the
/// volume admitted the medium; every reservation command ahead of the admission stays in the record.
fn gate_passed(gate: &[String]) -> Result<(), String> {
    let ok = |name: &str| {
        let success = format!("{name} Success ");
        gate.iter().any(|line| line.starts_with(&success))
    };
    let admitted = gate.iter().any(|line| line.starts_with("admitted "));
    if ok("Register") && ok("Acquire") && ok("Extended Report") && admitted {
        Ok(())
    } else {
        Err(format!("gate evidence incomplete: {gate:?}"))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn diagnostic(
    client: &mut store::LocalClient<'_>,
    read: kestrike::storage::store::Read<kestrike::failover::records::ShardRecord>,
    storage: &Storage<LinuxPlatform>,
    layout: Layout,
    (session, prior): (u64, u64),
) -> Result<(), String> {
    let mut record = *read.value();
    record.checkpoint = Some(NamedCheckpoint {
        slot: 0,
        session: prior,
        capture: 1,
        units: 1,
    });
    let read = client.replace(&read, record).map_err(debug)?;
    let mut possible = PossiblyNamed::new((record.shard, session), layout, record.checkpoint);
    let region = delta_blocks(&layout);
    let bounds = SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 1_000_000,
            queue_blocks: 64,
            oldest_ns: 30_000_000_000,
            uncertified: region,
        },
        step: region,
        margin: 0,
    };
    let (_, opened) = open_suffix(
        client,
        &mut possible,
        (read, Target::of(&record)),
        (storage, &[]),
        bounds,
    )
    .map_err(debug)?;
    if !opened {
        return Err("diagnostic mutation log stayed closed".into());
    }
    Ok(())
}

fn run(args: &Args) -> Result<Value, String> {
    let host = Host::system();
    let mut lock = OwnerLock::acquire(&args.state).map_err(debug)?;
    let (instance, boot) = host.instance_and_boot().ok_or("host identity")?;
    let mappings = lock.mappings().map_err(debug)?;
    mappings.check_current(&instance, &boot).map_err(debug)?;
    let mapped = mappings.nvme.ok_or("no mapped NVMe volume")?;
    if mapped.bdf != args.bdf
        || mapped.volume != args.volume.as_str()
        || mapped.kind != DeviceKind::Ebs
    {
        return Err("mapped device differs from the named shared EBS device".into());
    }
    let allowed = [pci(&args.bdf)?];
    let cores = CpuSet::current().map_err(debug)?;
    if !cores.contains(args.core as usize) || cores.len() != 1 {
        return Err("driver must be pinned to the declared CPU".into());
    }
    let (limits, bounds) = bounds()?;
    let layout = plan::layout();
    let physical = SegmentV2::open(
        Path::new("/var/run/clockbound/shm0"),
        Path::new("/dev/vmclock0"),
        plan::CLOCK.scale,
        4,
        1_000_000,
    )
    .map_err(debug)?;
    let scope = format!("{}-{}", args.end, args.arm);
    let calls = Cell::new(0);
    let mut tenure = None;
    lock.prepare_fresh(&host, 0, Key::attachment(args.incarnation), || {
        let (mut client, created, dir) = store::start(&args.state, &scope, args.volume, &calls)?;
        let bumped = client.bump(&created).map_err(debug)?;
        let committed = bumped.committed().clone();
        let session = Session::activate(bumped).map_err(debug)?;
        tenure = Some((client, committed, session, dir));
        Ok::<_, String>(())
    })
    .map_err(debug)?;
    let (mut client, committed, prior_session, lifetime) =
        tenure.ok_or("missing acknowledged tenure")?;
    let assignment = std::fs::read(args.state.join("assignment")).map_err(debug)?;
    let assignment = hex(&sha2::Sha256::digest(&assignment));
    let prior = prior_session.get();
    let bumped = client.bump(&committed).map_err(debug)?;
    let committed = bumped.committed().clone();
    let session = Session::activate(bumped).map_err(debug)?;
    let allow_no_iommu = match std::env::var("NO_IOMMU").as_deref() {
        Ok("1") => true,
        Ok("0") | Err(std::env::VarError::NotPresent) => false,
        _ => return Err("NO_IOMMU must be 0 or 1".into()),
    };
    let metadata = Imds::connect(60).map_err(debug)?;
    let mut storage = plan::storage(layout)?;
    let arena = plan::arena(limits)?;
    let env = Environment::initialize(&EnvConfig {
        core: args.core,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &allowed,
    })
    .map_err(debug)?;
    let mut registration =
        ArenaRegistration::register(&env, &arena, DmaPolicy { allow_no_iommu }).map_err(debug)?;
    let disk =
        match connect::connect_fresh(&host, &lock, &metadata, &mut registration, SPDK, limits) {
            Ok((disk, _)) => disk,
            Err(ConnectError::Attach(error)) => {
                let watchdog = Watchdog::arm(PATIENCE, Arc::new(Retain)).map_err(debug)?;
                registration.unregister(&watchdog).map_err(|retained| {
                    format!("connect: {error}; unregister: {:?}", retained.error)
                })?;
                env.finish(&watchdog).map_err(debug)?;
                return Err(format!("connect: {error}"));
            }
            Err(ConnectError::Controller(disk) | ConnectError::Unready(disk, _)) => {
                let watchdog = connect::stop(*disk, registration, PATIENCE)?;
                env.finish(&watchdog).map_err(debug)?;
                return Err("attach controller or DMA readiness refused".into());
            }
        };
    let id = session.get();
    let machine = Machine::gated(bounds, &session, disk.own());
    let authority = ServingAuthority::new(bounds, machine, Box::new(BootClock::default()), session);
    let witness = device::Witness::default();
    let device = device::Device::new(disk, &arena, &witness);
    let (outcome, disk) = match Volume::attach(
        &storage,
        &arena,
        device,
        Box::new(physical),
        authority,
        plan::TABLE_DEPTH,
        plan::TICK,
        &mut EngineBudget::new(1 << 28),
    ) {
        Ok(mut volume) => {
            let clock = Instant::now();
            let outcome = (|| {
                let format = bootstrap(&storage, &mut volume, &witness, clock)?;
                let gate = witness.gate.borrow().clone();
                gate_passed(&gate)?;
                let mut format_record = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(lifetime.join("format-id"))
                    .map_err(debug)?;
                writeln!(format_record, "{format}")
                    .and_then(|()| format_record.sync_all())
                    .and_then(|()| File::open(&lifetime)?.sync_all())
                    .map_err(debug)?;
                let logged = args.arm == "log-open";
                if logged {
                    diagnostic(&mut client, committed, &storage, layout, (id, prior))?;
                }
                let metadata_before = volume.report().metadata_done;
                let store_before = calls.get();
                let mut payloads: Vec<_> = (0..plan::KEYS)
                    .map(|key| plan::payload(args.seed, key))
                    .collect();
                let warm = work::run(
                    &storage,
                    &mut volume,
                    clock,
                    0,
                    plan::WARM,
                    &mut payloads,
                    false,
                )?;
                let store_between = calls.get();
                let timed = work::run(
                    &storage,
                    &mut volume,
                    clock,
                    plan::WARM,
                    args.rounds,
                    &mut payloads,
                    true,
                )?;
                let (warm_calls, timed_calls) =
                    (store_between - store_before, calls.get() - store_between);
                if warm_calls != 0 || timed_calls != 0 {
                    return Err(format!("store calls warm={warm_calls} timed={timed_calls}"));
                }
                let log_blocks = volume
                    .report()
                    .metadata_done
                    .checked_sub(metadata_before)
                    .ok_or("metadata count regressed")?;
                if logged != (log_blocks > 0) {
                    return Err(format!("unexpected completed journal writes: {log_blocks}"));
                }
                Ok::<_, String>(
                    json!({"boot":boot,"bdf":args.bdf,"volume":args.volume.as_str(),"end":args.end,
                    "arm":args.arm,"rounds":args.rounds,"seed":args.seed,"cpu":args.core,
                    "zero_writes":witness.zero_writes.get(),"roots_before_format":"Unformatted","format_id":format,
                    "gate":gate,"assignment_sha256":assignment,"session":id,"lifetime":lifetime,
                    "log_open":logged,"log_blocks":log_blocks,"published_checkpoint":false,"blocked":BLOCKED,
                    "store_calls_warm":warm_calls,"store_calls_timed":timed_calls,"warm":warm,"timed":timed}),
                )
            })();
            (outcome, stop_volume(volume))
        }
        Err((error, device)) => (Err(format!("volume attach: {error:?}")), device.spdk),
    };
    let watchdog = connect::stop(disk, registration, PATIENCE)?;
    drain(&mut storage)?;
    env.finish(&watchdog).map_err(debug)?;
    match arena.release().map_err(debug)? {
        Released::Complete => outcome,
        Released::Retained(area) => Err(format!("arena retained: {area:?}")),
    }
}

fn main() -> Result<(), String> {
    let args = Args::parse()?;
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: the handler accepts this signal ABI and only stores to a lock-free atomic.
        let old = unsafe { libc::signal(signal, request_stop as *const () as libc::sighandler_t) };
        if old == libc::SIG_ERR {
            return Err(debug(std::io::Error::last_os_error()));
        }
    }
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args.output)
        .map_err(debug)?;
    let record = run(&args)?;
    writeln!(output, "{record}")
        .and_then(|()| output.sync_all())
        .map_err(debug)
}
