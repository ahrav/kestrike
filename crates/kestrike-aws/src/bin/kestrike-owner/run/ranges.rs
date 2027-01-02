use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use kestrike::bind::supervise::POLICY;
use kestrike::bind::supervise::frames::Relayed;
use kestrike::bind::{Host, Metadata, NodePages};
use kestrike::failover::assignment::AuthenticatedAssignment;
use kestrike::failover::records::VolumeId;
use kestrike::host::BuiltHere;
use kestrike::host::config::{ClockSource, Config};
use kestrike::host::gone::Named;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::lab::{LabHeldDrive, LabRangesStore};
use kestrike::host::lane::Plane;
use kestrike::host::link::StatusCell;
use kestrike::host::owners::Owned;
use kestrike::host::plan;
use kestrike::host::range_process::{Finished, Pace, Process, Way, driven_on_linux};
use kestrike::host::range_serves::{Clocks, Given, RangeServes};
use kestrike::host::several::{Planned, Several};
use kestrike::host::several_start::Readied;
use kestrike::host::time_namespace::Source;
use kestrike::host::turns::reading;
use kestrike::native::{Asked, OwnerPorts, PortOf, bring_up_several};
use kestrike::net::ownership::Shard;
use kestrike::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT};
use kestrike::storage::{BootClock, EngineBudget, LinuxPlatform};

use super::clock::clocks;
use super::exits::End;
use super::hold::{Parked, Unproven};
use super::lines::{Lines, said};
use super::relayed::relayed;
use super::start::{Words, bound, qualified};

const PARK: Duration = Duration::from_micros(200);

const UNWOUND: &str = "the start of the owners, their loop or its release unwound, and no whole release is \
                       proven; a device may be left in reach of memory";

pub(crate) struct Composed<'c> {
    pub(crate) here: BuiltHere,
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
    pub(crate) words: &'c Words,
    pub(crate) lines: &'c Lines,
}

impl Composed<'_> {
    pub(crate) fn run(&self, ready: Readied) -> (End, String) {
        match self.raised(&ready) {
            Ok(ended) => ended,
            Err(why) => given_back(ready, why),
        }
    }

    fn pace<'p>(
        &self,
        time: &'p Source<'p>,
        now_us: &'p mut dyn FnMut() -> u64,
        park: &'p mut dyn FnMut(),
    ) -> Pace<'p> {
        Pace {
            policy: POLICY,
            ended: self.words.ended,
            time,
            now_us,
            park,
        }
    }

    fn relays<'r>(&self, cells: &'r [StatusCell]) -> Result<Vec<Relayed<'r>>, String> {
        let relay = |((shard, planned), cell): ((u32, &Planned), &'r StatusCell)| {
            let range = planned.range.as_str();
            let named = Shard::new(shard).zip(VolumeId::new(range));
            let (shard, volume) =
                named.ok_or_else(|| format!("the range `{range}` is no volume's name"))?;
            let process = self.words.incarnation;
            Ok(Relayed {
                cell,
                named: Named {
                    shard,
                    volume,
                    process,
                },
            })
        };
        let owners = (1..).zip(self.several.owners()).zip(cells);
        owners.map(relay).collect()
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
        let (source, call_us) = (first.config.clock, first.config.store_call_us);
        let store = LabRangesStore::open(ready.lock(), count)?.paced(call_us);
        store.first_records(&several.ranges(), ready.drive())?;
        said(
            err,
            format_args!(
                "store_call_us={call_us}: each request of the file store takes at least that long"
            ),
        );
        let word = match source {
            ClockSource::Segment => "segment",
            ClockSource::Fixture => "fixture",
        };
        said(
            err,
            format_args!("the clock source this start loaded: {word}"),
        );
        let cells: Vec<StatusCell> = planned.iter().map(|_| StatusCell::default()).collect();
        let relays = self.relays(&cells)?;
        let words: Vec<AtomicBool> = planned.iter().map(|_| AtomicBool::new(false)).collect();
        let ranges: Vec<Owned<'_>> = (words.iter().zip(&cells))
            .map(|(stop, cell)| Owned { stop, cell })
            .collect();
        let records = ready.cards().records();
        let told = |line: String| said(err, line);
        let gates = |assignment: &AuthenticatedAssignment| {
            let (_, gate, standby) = qualified(assignment, self.here);
            (gate, standby)
        };
        let plane = |config: &Config, volume: VolumeId| Plane(Box::new(config.listing(volume)));
        let client = |owner: usize| {
            let owner = u8::try_from(owner).map_err(|error| error.to_string())?;
            let (client, (shard, serving, _)) = store.client(owner)?;
            Ok((client, shard, serving))
        };
        let made = |stop: &AtomicBool| {
            let paths = (Path::new(DEFAULT_SEGMENT), Path::new(DEFAULT_MARKER));
            let made = clocks(source, paths, &plan::CLOCK, stop);
            let made =
                made.map_err(|refused| format!("the clock's reader is refused: {refused:?}"))?;
            Ok(Clocks {
                restart: made.restart,
                attachment: made.attachment,
            })
        };
        let (mut boot, mut last) = (BootClock::default(), 0_u64);
        let mut now_us = || {
            last = reading(&mut boot).map_or(last, |now| now.max(last));
            last
        };
        let dataplane = first.plan.dataplane();
        let (time, pages) = (Source::host(), NodePages::read(host));
        Ok(self.keys.with_view(|keys| {
            let serves = RangeServes::new(Given {
                host,
                metadata: self.metadata,
                keys,
                gates: &gates,
                client,
                plane: &plane,
                clocks: &made,
                platform: &|| LinuxPlatform,
                cells: &cells,
                out: &lines.out,
                err,
                said: &told,
                pause: &std::thread::sleep,
            });
            // A LOST CYCLE IS KNOWN WHERE IT IS FIRST SEEN: the value that each hold of this process asks is the flag that a range sets where it reads its store cycle as ended or as not proven, so a stop that is not proven behind that reading, inside the ranges' serving or in the release behind it, ends the run with the cycle's status.
            let unproven = Unproven::over(ready.held().is_some(), err, serves.cycle());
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
                            lent.registrations(),
                            lent.probe(),
                            ports.collect(),
                            Arc::clone(&asked),
                            Some(err),
                            &told,
                        );
                        let process = Process {
                            several,
                            ready,
                            host,
                            locks: self.locks,
                            permitted: self.permitted,
                            standing: self.standing,
                            controller: Some(self.controller),
                            bind: &bound,
                            ports: &ports,
                            serves: &serves,
                            ranges: &ranges,
                            stop,
                            said: &told,
                        };
                        let mut park = || std::thread::sleep(PARK);
                        let pace = self.pace(&time, &mut now_us, &mut park);
                        match driven_on_linux(&process, asked, pace, lent) {
                            Ok(ran) => ran,
                            Err(refused) => unproven
                                .hold(&format!("the owners' loop did not start: {refused:?}")),
                        }
                    },
                )
            };
            let ended = relayed(&relays, self.status, err, || contained(&unproven, up));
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
    undone(End::Failed, why, &ready.undone())
}

pub(crate) fn undone(whole: End, why: String, stays: &[String]) -> (End, String) {
    let end = if stays.is_empty() { whole } else { End::Failed };
    let stays: String = stays.iter().map(|stays| format!("; {stays}")).collect();
    (end, why + &stays)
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
mod tests;
