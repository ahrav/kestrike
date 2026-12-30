use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use kestrike::bind::supervise::POLICY;
use kestrike::bind::{Host, Metadata, NodePages};
use kestrike::failover::assignment::AuthenticatedAssignment;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::VolumeId;
use kestrike::host::config::Config;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::lab::{LabHeldDrive, LabRangesStore, lab_clock};
use kestrike::host::lane::Plane;
use kestrike::host::link::StatusCell;
use kestrike::host::owners::Owned;
use kestrike::host::range_process::{Finished, Pace, Process, Way, driven};
use kestrike::host::range_serves::{Given, RangeServes};
use kestrike::host::several::{Linux, Several};
use kestrike::host::several_start::Readied;
use kestrike::host::time_namespace::Source;
use kestrike::host::turns::reading;
use kestrike::host::{HostGate, LabQualification};
use kestrike::native::{Asked, OwnerPorts, PortOf, bring_up_several};
use kestrike::storage::{BootClock, EngineBudget, LinuxPlatform};

use super::exits::End;
use super::hold::{Parked, Unproven};
use super::lines::{Lines, said};
use super::start::bound;

const PARK: Duration = Duration::from_micros(200);

const UNWOUND: &str = "the start of the owners, their loop or its release unwound, and no whole release is \
                       proven; a device may be left in reach of memory";

pub(crate) struct Composed<'c> {
    pub(crate) host: &'c Host,
    pub(crate) metadata: &'c dyn Metadata,
    pub(crate) locks: &'c Path,
    pub(crate) keys: &'c PrincipalKeys,
    pub(crate) several: &'c Several,
    pub(crate) controller: &'c str,
    pub(crate) permitted: &'c [u32],
    pub(crate) standing: u32,
    pub(crate) stop: &'c AtomicBool,
    pub(crate) status: Option<&'c File>,
    pub(crate) lines: &'c Lines,
}

impl Composed<'_> {
    pub(crate) fn run(&self, ready: Readied) -> (End, String) {
        match self.raised(&ready) {
            Ok(ended) => ended,
            Err(why) => given_back(ready, why),
        }
    }

    fn raised(&self, ready: &Readied) -> Result<(End, String), String> {
        let Self {
            host,
            several,
            stop,
            lines,
            ..
        } = *self;
        let (planned, err) = (several.owners(), &lines.err);
        let first = planned.first().ok_or("the process plans no owner")?;
        let count = u8::try_from(planned.len()).map_err(|error| error.to_string())?;
        let store = LabRangesStore::open(ready.lock(), count)?;
        if self.status.is_some() {
            said(
                err,
                "the status pipe takes no status: this run relays none of its owners'",
            );
        }
        let cells: Vec<StatusCell> = planned.iter().map(|_| StatusCell::default()).collect();
        let words: Vec<AtomicBool> = planned.iter().map(|_| AtomicBool::new(false)).collect();
        let ranges: Vec<Owned<'_>> = (words.iter().zip(&cells))
            .map(|(stop, cell)| Owned { stop, cell })
            .collect();
        let records = ready.cards().records();
        let told = |line: String| said(err, line);
        let gates = |assignment: &AuthenticatedAssignment| {
            let qualification = LabQualification::new(assignment);
            (
                HostGate::lab(&qualification),
                StandbyGate::lab(&qualification),
            )
        };
        let plane = |config: &Config, volume: VolumeId| Plane(Box::new(config.listing(volume)));
        let client = |owner: usize| {
            let owner = u8::try_from(owner).map_err(|error| error.to_string())?;
            let (client, (shard, serving, _)) = store.client(owner)?;
            Ok((client, shard, serving))
        };
        let (mut boot, mut last) = (BootClock::default(), 0_u64);
        let mut now_us = || {
            last = reading(&mut boot).map_or(last, |now| now.max(last));
            last
        };
        let dataplane = first.plan.dataplane();
        let unproven = Unproven::of(ready.held().is_some(), err);
        let (time, pages) = (Source::host(), NodePages::read(host));
        Ok(self.keys.with_view(|keys| {
            let serves = RangeServes::new(Given {
                host,
                metadata: self.metadata,
                keys,
                gates: &gates,
                client,
                plane: &plane,
                clock: &lab_clock,
                platform: &|| LinuxPlatform,
                cells: &cells,
                out: &lines.out,
                err,
                said: &told,
                pause: &std::thread::sleep,
            });
            let units = first.plan.layout().units;
            let mut stage = LabHeldDrive::of(host, ready, first.plan.spdk(), count, units);
            let mut budget = EngineBudget::new(first.plan.allowance());
            let up = || {
                bring_up_several(
                    &dataplane,
                    ready,
                    Arc::new(Parked(unproven.clone())),
                    err,
                    LinuxPlatform,
                    &mut budget,
                    &mut stage,
                    |lent| {
                        said(err, pages.fall(&NodePages::read(host)));
                        let asked: Arc<Asked> = Arc::default();
                        let ports =
                            planned
                                .iter()
                                .zip(&records)
                                .map(|(planned, mappings)| PortOf {
                                    config: planned.plan.dataplane(),
                                    mappings,
                                });
                        let ports = OwnerPorts::new(
                            lent.registrations,
                            lent.probe,
                            ports.collect(),
                            Arc::clone(&asked),
                            Some(err),
                            &told,
                        );
                        let frames = unsafe { Linux::new(lent.registrations, asked) };
                        let process = Process {
                            several,
                            ready,
                            host,
                            locks: self.locks,
                            permitted: self.permitted,
                            standing: self.standing,
                            controller: Some(self.controller),
                            bind: &bound,
                            frames: &frames,
                            ports: &ports,
                            serves: &serves,
                            ranges: &ranges,
                            stop,
                            said: &told,
                        };
                        let pace = Pace {
                            policy: POLICY,
                            time: &time,
                            now_us: &mut now_us,
                            park: &mut || std::thread::sleep(PARK),
                        };
                        match driven(&process, pace, lent.drive) {
                            Ok(ran) => ran,
                            Err(refused) => unproven
                                .hold(&format!("the owners' loop did not start: {refused:?}")),
                        }
                    },
                )
            };
            let ended = contained(&unproven, up);
            let short = ended.short_pool(&dataplane, ready.held(), &NodePages::read(host));
            let finished = Finished::of(ended, serves.cycle_ended());
            let (end, mut line) = closed(finished, &unproven);
            if let Some(short) = short {
                line.push_str(&format!("; {short}"));
            }
            (end, line)
        }))
    }
}

pub(crate) fn contained<T>(unproven: &Unproven, up: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(up)).unwrap_or_else(|unwound| {
        std::mem::forget(unwound);
        unproven.hold(UNWOUND)
    })
}

pub(crate) fn given_back(ready: Readied, why: String) -> (End, String) {
    let mut line = why;
    for refused in ready.undone() {
        line.push_str("; ");
        line.push_str(&refused);
    }
    (End::Failed, line)
}

pub(crate) fn closed(finished: Finished, unproven: &Unproven) -> (End, String) {
    let (way, line) = match finished {
        Finished::Proven { way, line } => (way, line),
        Finished::Unproven { reset, line } => {
            let end = if reset { End::Cycle } else { End::Left };
            unproven.hold_as(end, &line)
        }
    };
    let end = match way {
        Way::Refused => End::Failed,
        Way::Reset => End::Cycle,
        Way::Asked => End::Stopped,
        Way::Faulted => End::Fault,
        Way::Spent => End::Rerun,
    };
    (end, line)
}

#[cfg(test)]
#[path = "ranges_tests.rs"]
mod tests;
