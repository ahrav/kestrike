use std::cell::Cell;
use std::fmt::Display;
use std::io::Write as _;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::cause::Cause;
use super::config::Config;
use super::cycle::CycleEnd;
use super::duties::{NamedVersion, STATUS_US, StoppedFills, StrayedRoll};
use super::exit::{Exit, Rerun};
use super::fencer::{Admitted, Kept};
use super::incarnation::{Announce, Composition, Device, Ending, Opening, Serving, Single};
use super::lane::{Lane, Plane};
use super::link::{Incarnation, Link, Status, StatusCell};
use super::owner_body::{Report, Tenure};
use super::panic_note::{self, Mark};
use super::plan::{Hosted, Plan};
use super::range_tenure::{self, Stuck};
use super::ranges;
use super::recover::Role;
use super::serve::{Attachment, Endpoint};
use super::several::{Frame, Lending, Lends, Serves};
use super::time_namespace::Source;
use super::turns::{Cycle, Parking, Turns, park, reading};
use super::{Duties, HostGate, Inputs};
use crate::bind::{FreshRecords, Host, Metadata, NvmeBinding, OwnerLock, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::assignment::{AuthenticatedAssignment, Content};
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::RegistrantLine;
use crate::failover::fresh::Refusals;
use crate::failover::identity::Key;
use crate::failover::poll::Holder;
use crate::failover::reconcile::StandbyGate;
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{self, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::report::{Ended, Phase, RecoveryStatus};
use crate::failover::restart::LocalSource;
use crate::native::{Dataplane, DeviceStopped, Handoff, Returned};
use crate::net::ownership::Shard;
use crate::net::{Keys, Owner, OwnerConfig};
use crate::storage::device::connect::{ConnectError, LentStart, admit_lent, connect_lent};
use crate::storage::device::{Leased, Native};
use crate::storage::portable::PhysicalClock;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    BootClock, DeviceNotes, HeadWord, Platform, SpdkAttachError, SpdkConfig, Storage, contain,
};

const TRIES: NonZeroU32 = NonZeroU32::new(3).unwrap();
const PATIENCE_US: u64 = 30_000_000;
const CHECK_US: u64 = 10_000;

pub type Opened<S, L> = (Client<S, L>, Shard, records::Host);

/// Runs `report`, a report of an accepted open that is sent by best effort, inside an unwind boundary, so
/// nothing it does reaches its caller: an unwind out of a driver's `opened` would end an accepted tenure.
/// The process's panic hook runs ahead of the boundary, as for every panic of the thread: it counts the
/// panic for the thread's owner and keeps its text where the process keeps one, so a run's end names it
/// and reads its cycle as it does behind any panic.
pub fn best_effort(report: impl FnOnce()) {
    let _ = contain(report);
}

/// Offers the registrant line of `opening` with its line feed to `registrants`, the handoff of its caller's
/// registrant lines, for the incarnation `incarnation` of `volume`: one `write` call for an accepted open
/// that carries its registrants, and none for a refused open, for an accepted one that carries none and
/// for a caller with no such handoff. A caller's `opened` runs it, so the offer stands behind the library's
/// offer of the open's line and on no writer of opens. The handoff takes the line whole or refuses it with
/// no wait, and its answer is dropped here: a line it turns down is counted there and offered no second
/// time. The offer runs under [`best_effort`]; the text is built from integers and bytes and the handoff's
/// take counts and sends, so nothing inside is known to unwind.
pub fn offer_registrant(
    registrants: Option<&Handoff>,
    volume: VolumeId,
    incarnation: Incarnation,
    opening: &Opening,
) {
    best_effort(|| {
        let (Opening::Warm(_, _, digests)
        | Opening::Cold(_, _, digests)
        | Opening::Fresh(_, _, digests)) = opening
        else {
            return;
        };
        let (Some(mut registrants), Some(digests)) = (registrants, *digests) else {
            return;
        };
        let line = RegistrantLine {
            volume,
            incarnation: incarnation.get(),
            registrants: digests,
        };
        let _ = registrants.write(format!("{line}\n").as_bytes());
    });
}

pub struct Clocks {
    pub restart: Box<dyn PhysicalClock>,
    pub attachment: Box<dyn PhysicalClock>,
}

pub struct Given<'p, P, C> {
    pub host: &'p Host,
    pub metadata: &'p dyn Metadata,
    pub keys: Keys<'p>,
    pub gates: &'p (dyn Fn(&AuthenticatedAssignment) -> (HostGate, StandbyGate) + Sync),
    pub client: C,
    pub plane: &'p (dyn Fn(&Config, VolumeId) -> Plane + Sync),
    pub clocks: &'p (dyn Fn(&AtomicBool) -> Result<Clocks, String> + Sync),
    pub platform: &'p (dyn Fn() -> P + Sync),
    pub cells: &'p [StatusCell],
    pub out: &'p Handoff,
    /// The handoff of the registrant lines, where the caller has one ([`offer_registrant`]).
    pub registrants: Option<&'p Handoff>,
    pub err: &'p Handoff,
    pub said: &'p (dyn Fn(String) + Sync),
    pub pause: &'p (dyn Fn(Duration) + Sync),
}

pub struct RangeServes<'p, P, C> {
    given: Given<'p, P, C>,
    cycle: AtomicBool,
}

impl<'p, P, C> RangeServes<'p, P, C> {
    pub fn new(given: Given<'p, P, C>) -> Self {
        Self {
            given,
            cycle: AtomicBool::new(false),
        }
    }

    pub fn cycle_ended(&self) -> bool {
        self.cycle.load(Ordering::Acquire)
    }
}

struct Begun<S, L> {
    gate: HostGate,
    standby: StandbyGate,
    client: Client<S, L>,
    shard: Shard,
    inputs: Inputs,
    caps: OwnerConfig,
    binding: Binding,
    key: Key,
    clocks: Clocks,
}

struct Unbegun {
    why: String,
    cycle: Option<CycleEnd>,
}

impl From<String> for Unbegun {
    fn from(why: String) -> Self {
        Self { why, cycle: None }
    }
}

struct Beside<'l, 'p> {
    clock: BootClock,
    host: &'p Host,
    lock: &'l OwnerLock,
    metadata: &'p dyn Metadata,
    config: SpdkConfig,
}

struct Lease<'f, P: Platform> {
    owner: usize,
    config: &'f Config,
    plan: &'f Plan,
    incarnation: Incarnation,
    ended: Option<Ended>,
    unsettled: bool,
    storage: &'f Storage<P>,
    stop: &'f AtomicBool,
    report: &'f Report<'f>,
    panics: Mark,
    head: HeadWord,
    mapped: NvmeBinding,
    say: &'f dyn Fn(&dyn Display),
}

struct Lived<S, L> {
    exit: Exit,
    left: Option<Exit>,
    waits: bool,
    role: Option<Role>,
    seen: Option<CycleEnd>,
    install: Option<String>,
    late: Option<String>,
    unpublished: Option<Box<Status>>,
    client: Option<Client<S, L>>,
    proof: Option<DeviceStopped>,
    stuck: Vec<Stuck>,
}

struct Statuses<'f> {
    link: &'f Link,
    cell: Option<&'f StatusCell>,
    report: &'f Report<'f>,
    say: &'f dyn Fn(&dyn Display),
    phase: Cell<Option<Phase>>,
    refused: Cell<Option<Box<Status>>>,
}

impl Statuses<'_> {
    fn pass(&self) {
        if !self.link.status.waiting() {
            return;
        }
        while let Some(status) = self.link.status.take() {
            self.report.status(&status);
            if self.phase.replace(Some(status.phase)) != Some(status.phase) {
                (self.say)(&format_args!("phase {:?}", status.phase));
            }
            let taken = self.cell.is_none_or(|cell| cell.publish(status));
            self.refused.set((!taken).then(|| Box::new(status)));
        }
    }
}

#[derive(Default)]
struct Told {
    checked: u64,
    noted: DeviceNotes,
    rolling: Option<StrayedRoll>,
    stopped: Option<StoppedFills>,
    named: Option<NamedVersion>,
    held: Option<(&'static str, Option<String>)>,
}

fn unserved<C>(label: Option<Ended>, done: bool) -> Tenure<C, ()> {
    Tenure {
        label,
        planned: false,
        done,
        unpublished: None,
        client: None,
        returned: None,
        proof: None,
        stuck: Vec::new(),
        cause: None,
    }
}

fn refused_attach<D>(why: AdmissionError) -> ConnectError<D> {
    ConnectError::Attach(SpdkAttachError::Authority(why))
}

impl<P, C, S, L> RangeServes<'_, P, C>
where
    P: Platform + 'static,
    C: Fn(usize) -> Result<Opened<S, L>, String> + Sync,
    S: Store + Send,
    L: WatermarkLog + Send,
{
    fn begun<N: Native>(
        &self,
        owner: usize,
        (plan, storage): (&Plan, &Storage<P>),
        lock: &OwnerLock,
        seat: &crate::storage::Seat<N>,
        stop: &AtomicBool,
    ) -> Result<Begun<S, L>, Unbegun> {
        let given = &self.given;
        let clocks = (given.clocks)(stop)?;
        let admitted = lock.admitted_binding(given.host, given.metadata);
        let (assignment, binding) =
            admitted.map_err(|error| format!("the assignment: {error:?}"))?;
        let fields = assignment.fields();
        if let Content::Incarnation(root) = fields.content {
            let why = format!(
                "the assignment: it expects the content of incarnation {root} and gives no permission to \
                 format; this build brings a range up to no expected content"
            );
            return Err(why.into());
        }
        let named = (
            VolumeId::new(&fields.volume),
            InstanceId::new(&fields.instance),
        );
        let (Some(volume), Some(instance)) = named else {
            let unnamed = "the assignment names a volume or an instance no record names";
            return Err(unnamed.to_owned().into());
        };
        let (gate, standby) = (given.gates)(&assignment);
        let (mut client, shard, host) = (given.client)(owner)?;
        let holder = Holder {
            volume,
            host,
            instance,
        };
        let mapped = (storage, seat.entry());
        let inputs = ranges::inputs(plan, &mut client, (shard, holder), mapped, seat.head());
        let inputs = inputs.map_err(|why| Unbegun {
            why,
            cycle: CycleEnd::of(&client.outcomes()),
        })?;
        let inputs =
            inputs.ok_or_else(|| "the reservation limits and the bounds disagree".to_owned())?;
        Ok(Begun {
            gate,
            standby,
            client,
            shard,
            inputs,
            caps: plan.owner(storage)?,
            binding,
            key: Key::attachment(fields.incarnation),
            clocks,
        })
    }

    fn reader(
        &self,
        owner: usize,
        plan: &Plan,
        reader: super::plan::Reader,
        say: &dyn Fn(&dyn Display),
    ) {
        let cpus = plan.recovery_set();
        #[expect(
            clippy::disallowed_methods,
            reason = "the reader waits for the card's driver, which a simulated owner's transport does not have"
        )]
        let started = std::thread::Builder::new().spawn(move || {
            panic_note::adopt(Some(owner));
            let placed = cpus.apply_current();
            reader.run(|| match &placed {
                Ok(()) => Ok(()),
                Err(error) => Err(format!(
                    "the owner's reader is not placed on the recovery CPUs: {error}"
                )),
            });
        });
        if let Err(error) = started {
            say(&format_args!(
                "its reader did not start, and its egress is not shaped: {error}"
            ));
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one composition names each part of an incarnation once"
    )]
    fn lived<'b, 'e, 'l, N: Native>(
        &self,
        lease: &Lease<'_, P>,
        begun: Begun<S, L>,
        mut dataplane: Dataplane<'b, 'e, P>,
        beside: &'b Beside<'l, '_>,
        lending: &Lending<'_, 'l, N>,
    ) -> (Option<Returned<'b, 'e>>, Lived<S, L>) {
        let given = &self.given;
        let Lease {
            owner,
            config,
            plan,
            incarnation,
            storage,
            stop,
            say,
            ..
        } = *lease;
        let Begun {
            gate,
            standby,
            client,
            inputs,
            caps,
            binding,
            key,
            clocks: Clocks {
                restart,
                attachment,
            },
            ..
        } = begun;
        let volume = inputs.holder().volume;
        let reach = identity_reach(lease.mapped.kind, lease.mapped.pci);
        let (install, late) = (Cell::new(None::<String>), Cell::new(None::<String>));
        let registration = dataplane.registration;
        let connect = Admitted(|kept: Kept| {
            let lender = (beside.host, beside.lock, beside.metadata);
            let leased = || {
                lending
                    .take()
                    .ok_or(refused_attach(AdmissionError::Binding))
            };
            let connected = match kept {
                Kept::Admission(admission) => {
                    let start = LentStart::Fresh(admission);
                    connect_lent(leased()?, lender, registration, start, reach)
                }
                Kept::Built(built) => {
                    let record = LocalSource::local(beside.lock);
                    let record = record.map_err(|_| refused_attach(AdmissionError::Record))?;
                    let start = LentStart::Restart(record, &built);
                    connect_lent(leased()?, lender, registration, start, reach)
                }
            };
            match &connected {
                Err(ConnectError::Unready(_, unready)) => install.set(Some(format!("{unready:?}"))),
                Err(ConnectError::Controller(_)) => {
                    install.set(Some("the controller's readiness sample failed".to_owned()));
                }
                Ok(_) | Err(ConnectError::Attach(_)) => {}
            }
            connected
        });
        let single = Single {
            mapped: lease.mapped.clone(),
            admit: Box::new(move |reach| {
                let Beside {
                    host,
                    lock,
                    metadata,
                    config,
                    ..
                } = beside;
                admit_lent(host, lock, *metadata, *config, reach)
            }),
        };
        let mut local = FreshRecords {
            lock: beside.lock,
            host: beside.host,
            metadata: beside.metadata,
            binding,
            key,
        };
        let link = Link::default();
        let statuses = Statuses {
            link: &link,
            cell: given.cells.get(owner),
            report: lease.report,
            say,
            phase: Cell::new(None),
            refused: Cell::new(None),
        };
        let (turns, mut boot) = (Turns::default(), BootClock::default());
        let now_us = || {
            statuses.pass();
            turns.turn(reading(&mut boot), stop, given.pause)
        };
        let (hosted, reader) = Hosted::read_at_once(
            restart,
            (given.platform)(),
            Box::new(BootClock::default()),
            *dataplane.budget,
        )
        .rereading(&mut dataplane.transport);
        self.reader(owner, plan, reader, say);
        let unbound = |_: records::Host| None::<InstanceId>;
        let (mut listing, mut refusals) = ((given.plane)(config, volume), Refusals::default());
        let mut recovery = RecoveryStatus::NO_ATTEMPT;
        let mut witness_us = || turns.last();
        let mut persist = |_: Key| Err::<LocalRecord, AdmissionError>(AdmissionError::Record);
        let mut attached = || false;
        let (mut opens, mut record, mut sink) = (given.out, given.err, given.err);
        let time = Source::host();
        let composition = Composition {
            announce: Announce {
                link: &link,
                run: (std::process::id(), incarnation),
                ended: lease.ended,
                unsettled: lease.unsettled,
                tries: TRIES,
                taken_us: 0,
            },
            inputs: &inputs,
            instance: &unbound,
            execution: incarnation.execution(),
            client,
            local: &mut local,
            state: &config.state,
            plane: &mut listing,
            refusals: &mut refusals,
            device: Device {
                connect,
                arena: dataplane.arena,
                clock: &beside.clock,
                single: Some(single),
            },
            clock: Box::new(BootClock::default()),
            recovery: &mut recovery,
            attachment: Attachment {
                storage,
                clock: attachment,
                depth: plan.depth(),
                grant: plan.grant(),
                tick: plan.tick(),
            },
            endpoint: Endpoint {
                config: caps,
                keys: given.keys,
                transport: dataplane.transport,
                receive: dataplane.view,
                body_check_cpus: plan.body_check_cpus().to_vec(),
            },
            budget: dataplane.budget,
            serving: Serving {
                status_us: Some(STATUS_US),
                ..plan.serving((given.plane)(config, volume), config.periods, hosted)
            },
            stop,
            witness_us: &mut witness_us,
            window_us: 0,
            persist: &mut persist,
            attached: &mut attached,
            record: &mut record,
            sink: &mut sink,
            opens: &mut opens,
            patience_us: PATIENCE_US,
            time: &time,
        };
        let cycle = Cell::new(None::<CycleEnd>);
        let (parking, parked) = (Cell::new(Parking::Unstopped), Cell::new(0_u64));
        let mut told = Told::default();
        #[expect(
            clippy::disallowed_methods,
            reason = "the store lane borrows the storage for the incarnation; a simulated owner runs its lane inline"
        )]
        let ended = std::thread::scope(|threads| {
            let lane = |client: &mut Option<Client<S, L>>| {
                let tallied = client.as_ref().map(Client::outcomes);
                if let Some(end) = tallied.as_ref().and_then(CycleEnd::of) {
                    cycle.set(Some(end));
                    return Err(std::io::Error::other(end.to_string()));
                }
                Lane::start(&gate, threads, client, storage, plan.recovery_set())
            };
            let vet = |client: &mut Client<S, L>,
                       role: Role,
                       volume: &VolumeRecord,
                       shard: &ShardRecord| {
                ranges::vet(plan, client, (role, &config.state), volume, shard)
            };
            let opened = |opening: &Opening| {
                offer_registrant(given.registrants, volume, incarnation, opening);
                if let Opening::Refused(cause @ Cause::Late(_)) = opening {
                    late.set(Some(cause.to_string()));
                }
            };
            range_tenure::tenure(
                (&gate, standby),
                composition,
                now_us,
                (vet, lane, opened),
                |owner: &mut Owner<'_, '_, '_, _, _, _>, duties: &Duties<'_, _, _, _>, now| {
                    if now.saturating_sub(told.checked) < CHECK_US {
                        return None;
                    }
                    told.checked = now;
                    lease.report.rooted(owner.volume_format_id(), |format| {
                        if !lease.head.formatted(format) {
                            say(&"the drive's holder took no format of the first range's roots");
                        }
                    });
                    told.turned(owner, duties, say);
                    let end = duties.observed().store.as_ref().and_then(CycleEnd::of)?;
                    cycle.set(Some(end));
                    Some(end.exit())
                },
                |bound_us| {
                    statuses.pass();
                    if !lending.holds() {
                        parking.set(Parking::Stopped);
                    }
                    park(&parking, stop, &parked, bound_us, given.pause)
                },
                lending,
            )
        });
        statuses.pass();
        let range_tenure::Ended {
            ending:
                Ending {
                    exit,
                    role,
                    left,
                    client,
                    unpublished,
                    ..
                },
            port,
            proof,
            stuck,
        } = ended;
        let (exit, left) = turns.ended(exit, left);
        let lived = Lived {
            exit,
            left,
            waits: parking.get() == Parking::Standby,
            role,
            seen: cycle.get(),
            install: install.take(),
            late: late.take(),
            unpublished: unpublished.or_else(|| statuses.refused.take()),
            client,
            proof,
            stuck,
        };
        (port.map(Returned::from), lived)
    }

    fn closed(
        &self,
        lived: Lived<S, L>,
        panics: Mark,
        say: &dyn Fn(&dyn Display),
    ) -> Tenure<Client<S, L>, ()> {
        let Lived {
            exit,
            left,
            waits,
            role,
            seen,
            install,
            late,
            unpublished,
            client,
            proof,
            stuck,
        } = lived;
        let ended = Tenure {
            unpublished,
            client,
            proof,
            stuck,
            ..unserved(None, false)
        };
        if waits {
            let named = match role {
                Some(Role::Unnamed) => "in no role",
                _ => "standby, and this build runs no standby's wait",
            };
            let why = format!("the records name this host {named}; no recovery ran");
            say(&why);
            return Tenure {
                cause: Some(why),
                ..ended
            };
        }
        let tallied = ended
            .client
            .as_ref()
            .map(|client| CycleEnd::of(&client.outcomes()));
        let cycle = Cycle::read(seen, tallied, (&exit, left.as_ref()), panics.struck());
        let last = left.as_ref().filter(|_| exit.parks()).unwrap_or(&exit);
        let planned = matches!(last, Exit::Stopped | Exit::Rerun(Rerun::Planned));
        let mut line = format!("ended {exit:?}");
        for (what, why) in [
            (
                "its park ended",
                left.as_ref().map(|left| format!("{left:?}")),
            ),
            ("the connect's install is refused:", install),
            ("a device command passed its deadline:", late),
        ] {
            if let Some(why) = why {
                line.push_str(&format!("; {what} {why}"));
            }
        }
        let whole = cycle == Cycle::Whole;
        match cycle {
            Cycle::Whole => {}
            Cycle::Ended(end) => line.push_str(&format!("; {end}")),
            Cycle::Unproven => line.push_str("; cycle: the cycle's end is not proven"),
        }
        if !whole {
            self.cycle.store(true, Ordering::Release);
            line.push_str(
                "; the owner starts no more in this process, and its next start follows a reset",
            );
        }
        if !planned || !whole {
            say(&line);
        }
        Tenure {
            label: Some(if whole {
                Ended::from(last)
            } else {
                Ended::Fault
            }),
            planned: planned && whole,
            done: !whole,
            cause: Some(line),
            ..ended
        }
    }
}

impl Told {
    fn turned<'l, 'a, S, L, P, D, T>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        duties: &Duties<'l, S, L, P>,
        say: &dyn Fn(&dyn Display),
    ) where
        S: Store,
        L: WatermarkLog,
        P: Platform,
        D: crate::storage::Disk,
        T: crate::net::Datagrams<'a>,
    {
        let strayed = duties.strayed_roll(owner);
        if strayed != self.rolling {
            self.rolling = strayed;
            strayed.iter().for_each(|roll| say(roll));
        }
        let fills = duties.stopped_fills(owner);
        if fills != self.stopped {
            self.stopped = fills;
            fills.iter().for_each(|fills| say(fills));
        }
        let named = duties.named_version(owner);
        let known = |named: &NamedVersion| self.named.is_some_and(|told| told.covers(named));
        if let Some(named) = named.filter(|named| !known(named)) {
            say(&named);
            self.named = Some(named);
        }
        let notes = owner.device_notes();
        if notes != self.noted {
            notes.since(&self.noted).for_each(|note| say(&note));
            self.noted = notes;
        }
        if duties.start_changed(&mut self.held)
            && let Some(refusal) = duties.start_refused()
        {
            let words = duties.start_words().map(|words| format!(": {words}"));
            say(&format_args!(
                "a planned restart is held: the next start is refused at its stage {}: {refusal:?}{}",
                refusal.stage(),
                words.as_deref().unwrap_or("")
            ));
        }
    }
}

impl<'e, P, C, S, L, N, Q> Serves<P, N, Q> for RangeServes<'_, P, C>
where
    P: Platform + 'static,
    C: Fn(usize) -> Result<Opened<S, L>, String> + Sync,
    S: Store + Send,
    L: WatermarkLog + Send,
    N: Native,
    Q: Lends<'e, P>,
    Q::Refusal: std::fmt::Debug,
{
    type Client = Client<S, L>;
    type Returned<'l> = ();

    fn serve<'l, 't>(
        &self,
        ports: &Q,
        frame: Frame<'l, '_, 't, P, N, Q::Up<'t>>,
    ) -> Tenure<Client<S, L>, ()> {
        let Frame {
            owner,
            config,
            plan,
            incarnation,
            ended,
            unsettled,
            lock,
            storage,
            arena,
            registration,
            seat,
            port,
            budget,
            stop,
            report,
            panics,
            serial,
        } = frame;
        let given = &self.given;
        let mapped = seat.entry().clone();
        let say = |line: &dyn Display| (given.said)(format!("owner {owner}: {line}"));
        let begun = match self.begun(owner, (plan, storage), lock, &seat, stop) {
            Ok(begun) => begun,
            Err(Unbegun { why, cycle }) => {
                let behind = cycle.map_or_else(String::new, |end| {
                    self.cycle.store(true, Ordering::Release);
                    format!(
                        "; {end}; the owner starts no more in this process, and its next start follows a reset"
                    )
                });
                let why = format!("its start is refused: {why}{behind}");
                say(&why);
                return Tenure {
                    cause: Some(why),
                    ..unserved(ended, cycle.is_some())
                };
            }
        };
        let serves = format!(
            "serves range {} as shard {}",
            mapped.volume,
            begun.shard.get()
        );
        let head = seat.head_word();
        let leased = Leased::new(seat, lock, registration);
        let (clock, turns, word) = (
            Cell::new(Some(BootClock::default())),
            Turns::default(),
            AtomicBool::new(false),
        );
        let now_us = || {
            let mut read = clock.take().unwrap_or_default();
            let now = turns.turn(reading(&mut read), &word, given.pause);
            clock.set(Some(read));
            now
        };
        let pause = || (given.pause)(Duration::from_micros(super::turns::STEP_US));
        let lending = Lending::new(leased, (owner, serial), &now_us, &pause);
        let lease = Lease {
            owner,
            config,
            plan,
            incarnation,
            ended,
            unsettled,
            storage,
            stop,
            report,
            panics,
            head,
            mapped,
            say: &say,
        };
        let mut beside = Beside {
            clock: BootClock::default(),
            host: given.host,
            lock,
            metadata: given.metadata,
            config: plan.spdk(),
        };
        let places = (arena, &*registration);
        let lived = ports.lend(port, places, budget, &mut beside, |dataplane, beside| {
            let function = &dataplane.startup.bdf;
            say(&format_args!(
                "{serves} through the network function {function}"
            ));
            if let Some(line) = dataplane.startup.short_ring() {
                say(&line);
            }
            self.lived(&lease, begun, dataplane, beside, &lending)
        });
        match lived {
            Ok(lived) => self.closed(lived, lease.panics, &say),
            Err(refused) => {
                let why = format!("its port lends no dataplane: {refused:?}");
                say(&why);
                let (proof, stuck) = lending.given_up();
                Tenure {
                    proof,
                    stuck,
                    cause: Some(why),
                    ..unserved(Some(Ended::Fault), false)
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "range_serves_tests.rs"]
pub(crate) mod tests;
