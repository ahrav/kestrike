use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::clocked::Provider;
use super::commands::Var;
use super::device::{Bound, noted};
use super::inputs::Reader;
use super::owner::Cut;
use super::phases::{Plan as Phases, Ran};
use super::samples::Samples;
use super::shipped::{
    Behind, Card, Control, Custody, Marks, Plan, Report, STORE_MS, Seats, Sizes, drive,
};
use crate::bind::{Imds, Metadata};
use crate::failover::attachments::InstanceId;
use crate::failover::restart::LocalSource;
use crate::net::MAX_DATAGRAM;
use crate::net::link::{Faults, LinkEnd, network};

pub(crate) const OWNER: &str = "OWNER";
pub(crate) const PRODUCT: &str = "product";
pub(crate) const STORE: &str = "STORE_MS";
pub(crate) const SERVE: &str = "SERVE_S";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turned {
    pub(crate) store_ms: u64,
    pub(crate) serve_s: u64,
}

pub(crate) fn asked(var: Var<'_>) -> Result<Option<Turned>, String> {
    let word =
        |name: &str| var(&Reader::name(name)).map(|word| word.to_string_lossy().into_owned());
    match word(OWNER).as_deref() {
        None => return Ok(None),
        Some(PRODUCT) => {}
        Some(other) => {
            let name = Reader::name(OWNER);
            return Err(format!("{name}: {other}: the one word is {PRODUCT}"));
        }
    }
    let count = |name: &str, unset: u64| match word(name) {
        None => Ok(unset),
        Some(digits) => {
            let read = digits.parse::<u64>();
            read.map_err(|_| format!("{}: a count", Reader::name(name)))
        }
    };
    Ok(Some(Turned {
        store_ms: count(STORE, STORE_MS)?,
        serve_s: count(SERVE, 5)?,
    }))
}

struct Unanswered;

impl Metadata for Unanswered {
    fn get(&self, _: &str) -> std::io::Result<String> {
        Err(std::io::ErrorKind::NotConnected.into())
    }
}

struct Unplugged;

impl Card for Unplugged {
    type Transport<'a> = LinkEnd<'a>;

    fn open<'a>(&mut self, _: u32, _: usize) -> LinkEnd<'a> {
        let (_, owner_end, _) = network(64, MAX_DATAGRAM, 21, [Faults::default(); 2]);
        owner_end
    }

    fn moved(&self) -> u64 {
        0
    }

    fn close<'a>(&mut self, _: Option<LinkEnd<'a>>) -> Result<(), String> {
        Ok(())
    }
}

fn turn(
    turned: Turned,
    bench: &mut Bound<'_, '_>,
    phases: &Phases,
    var: Var<'_>,
) -> Result<Vec<Report>, String> {
    let (env, bytes) = (bench.env, bench.bytes);
    let cpus = phases
        .shape
        .cpus
        .ok_or("recovery-cpus: the shape states none")?;
    let (lock, _) = bench.sessions.lent();
    let lock = &lock.0;
    let mappings = lock
        .mappings()
        .map_err(|error| format!("the mappings: {error:?}"))?;
    let mapped = mappings.nvme.ok_or("the mappings record no volume")?;
    let record = LocalSource::local(lock).map_err(|error| {
        format!(
            "the host-local record: {error:?}: lay it with the gated prepare of the device's kind"
        )
    })?;
    let instance = InstanceId::new(&record.binding().instance);
    let instance = instance.ok_or("the host-local record's instance names no record")?;
    let host = crate::bind::Host::system();
    let imds = Imds::connect(60);
    let metadata: &dyn Metadata = match &imds {
        Ok(imds) => imds,
        Err(error) => {
            noted("instance metadata", &error.kind());
            &Unanswered
        }
    };
    let mut recovery = cpus.recovery();
    let free: Vec<usize> = recovery.cpus().collect();
    let peers: Vec<usize> = free.iter().rev().take(2).copied().collect();
    for peer in &peers {
        recovery.remove(*peer);
    }
    let seats = Seats {
        owner: Some(cpus.owner()),
        recovery,
        node: cpus.node(),
        peers,
    };
    let largest = phases.shape.classes.iter().map(|class| class.body).max();
    let sizes = Sizes {
        volume_bytes: bytes,
        keys_max: phases.shape.keys,
        object_bytes: largest.ok_or("the shape states no class")? as u64,
        engine_bytes: crate::host::config::ENGINE_BYTES,
    };
    let state = lock.directory().anchored();
    let plan = Plan::of(&sizes, &mapped, (&state, instance), seats, turned.store_ms)?;
    let store = Behind::new(turned.store_ms);
    let marks = Marks::laid(&state).map_err(|error| format!("the watermark's file: {error}"))?;
    let custody = Custody {
        env,
        lock,
        host: &host,
        metadata,
        bytes,
        clock: Provider::named(var)?,
    };
    let mut reports = Vec::new();
    for incarnation in 1..=2 {
        let control = Control::default();
        let over = AtomicBool::new(false);
        let driven = std::thread::scope(|threads| {
            threads.spawn(|| {
                let _ = plan.seats().recovery.apply_current();
                let ended = || over.load(Ordering::Acquire);
                while !control.live.load(Ordering::Acquire) && !ended() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let live = Instant::now();
                while live.elapsed() < Duration::from_secs(turned.serve_s) && !ended() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                control.stop.store(true, Ordering::Release);
            });
            let grounds = (&store, &marks);
            let driven = drive(
                &custody,
                &plan,
                grounds,
                &mut Unplugged,
                &control,
                incarnation,
            );
            over.store(true, Ordering::Release);
            driven
        });
        bench.started.extend(driven.started);
        bench.unstopped |= driven.unstopped;
        let report = driven.report?;
        let clean = report.closed_cleanly;
        reports.push(report);
        if !clean {
            break;
        }
    }
    Ok(reports)
}

pub(crate) fn ran(turned: Turned, bench: &mut Bound<'_, '_>, phases: &Phases, var: Var<'_>) -> Ran {
    let cut = match turn(turned, bench, phases, var) {
        Ok(reports) => {
            let mut clean = true;
            for report in &reports {
                clean &= report.closed_cleanly;
                let stated = serde_json::to_string(report);
                let stated = stated.unwrap_or_else(|error| format!("{{\"unstated\":\"{error}\"}}"));
                let _ = super::measure::tagged(&mut super::tools::Printed, "cell-shipped", &stated);
            }
            (!clean).then(|| Cut::new("the shipped owner's life did not close clean"))
        }
        Err(why) => Some(Cut::new(why)),
    };
    Ran {
        samples: Samples::bounded(phases.samples_limit),
        opens: Vec::new(),
        peaks: Vec::new(),
        drained: Vec::new(),
        written: Vec::new(),
        drive_seconds: Vec::new(),
        restart_wait_us: None,
        busy: Vec::new(),
        concurrency: phases.shape.concurrency,
        fills: phases.fills.unwrap_or(phases.shape.concurrency),
        journal: super::journal::Journaled::default(),
        cut,
    }
}
