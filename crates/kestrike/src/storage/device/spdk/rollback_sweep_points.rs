use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::super::identify_fixture::SECTORS;
use super::super::checks::IdentityPart;
use super::super::limits::LimitsError;
use super::*;
use crate::bind::authority_tests::Setup;

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn address() -> String {
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    let (domain, bus) = (0x1000 + (next >> 16), next >> 8 & 0xff);
    format!(
        "{domain:04x}:{bus:02x}:{:02x}.{}",
        next >> 3 & 0x1f,
        next & 7
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Point {
    Absent,
    Serial,
    Model,
    Pci,
    Capture,
    NoReport,
    Limits,
    Share,
    Sector,
    Capacity,
    Unsupplied,
    Held,
    Done,
    Submit,
    Status,
    Other,
    Changed,
    Qpair,
}

fn plant(point: Point, script: &mut Script) {
    script.feature_host_id = crate::failover::assignment_tests::record()
        .pair()
        .exhid
        .bytes();
    match point {
        Point::Absent => script.no_namespace = true,
        Point::Serial => script.controller.as_mut().unwrap().sn[0] = 0x23,
        Point::Model => script.controller.as_mut().unwrap().mn[0] = 0x23,
        Point::Pci => script.pci = Some((0x1d0f, 0xcd00)),
        Point::Capture => script.namespace_data = None,
        Point::NoReport => {
            script.controller.as_mut().unwrap().ctratt =
                spdk_sys::spdk_nvme_cdata_ctratt { raw: 0 };
        }
        Point::Limits => script.facts.as_mut().unwrap().boundary = 3,
        Point::Share => script.facts.as_mut().unwrap().max_queue_size = 2,
        Point::Sector => script.facts.as_mut().unwrap().sector_size = 4096,
        Point::Capacity => script.facts.as_mut().unwrap().sectors = SECTORS + 8,
        Point::Unsupplied => {}
        Point::Held | Point::Done => script.feature_held = true,
        Point::Submit => script.feature_rc = -libc::ENOMEM,
        Point::Status => script.feature_status = 0x0002 << 1,
        Point::Other => script.feature_host_id = [0x77; 16],
        Point::Changed => {
            script.facts.as_mut().unwrap().sectors = SECTORS;
            script.polling = Some(Box::new(|| {
                SCRIPT.with_borrow_mut(|script| {
                    script.facts.as_mut().unwrap().sectors = SECTORS + 8;
                });
            }));
        }
        Point::Qpair => script.no_qpair = true,
    }
}

fn names(point: Point, failing: bool, refusal: &SpdkAttachError) -> bool {
    use SpdkAttachError as E;
    let polled = matches!(
        point,
        Point::Held | Point::Done | Point::Status | Point::Other | Point::Changed | Point::Qpair
    );
    if failing && polled {
        return matches!(refusal, E::HostIdUnconfirmed(HostIdFailure::Poll(rc)) if *rc == -libc::ENXIO);
    }
    match point {
        Point::Absent | Point::Changed => matches!(refusal, E::Identity(IdentityPart::Namespace)),
        Point::Serial => matches!(refusal, E::Identity(IdentityPart::Serial { .. })),
        Point::Model => matches!(refusal, E::Identity(IdentityPart::Model { .. })),
        Point::Pci => matches!(refusal, E::Identity(IdentityPart::Pci { .. })),
        Point::Capture => matches!(refusal, E::Capture),
        Point::NoReport => matches!(refusal, E::ExtendedReportUnsupported),
        Point::Limits => matches!(refusal, E::Limits(LimitsError::Boundary(3))),
        Point::Share => matches!(refusal, E::ReservationLimits),
        Point::Sector | Point::Capacity => matches!(refusal, E::Geometry),
        Point::Unsupplied => matches!(refusal, E::Unsupplied(_)),
        Point::Held | Point::Done => {
            matches!(refusal, E::HostIdUnconfirmed(HostIdFailure::Timeout))
        }
        Point::Submit => matches!(refusal, E::HostIdUnconfirmed(HostIdFailure::Submit(_))),
        Point::Status => matches!(refusal, E::HostIdUnconfirmed(HostIdFailure::Status(_))),
        Point::Other => matches!(refusal, E::HostIdMismatch),
        Point::Qpair => matches!(refusal, E::Qpair(_)),
    }
}

fn arm(point: Point) {
    if point == Point::Done {
        Scripted::on_disconnect(Box::new(|| {
            SCRIPT.with_borrow_mut(|script| script.feature_held = false);
        }));
    }
}

fn handed_out_again(address: usize) -> bool {
    use std::alloc::Layout;
    assert_eq!(
        Layout::new::<[u16; 10]>(),
        Layout::new::<super::super::admin::AdminRequest<16>>(),
        "premise: a probe has the request's layout"
    );
    let probes: Vec<Box<[u16; 10]>> = (0..256).map(|_| Box::new([0; 10])).collect();
    probes
        .iter()
        .any(|probe| std::ptr::from_ref::<[u16; 10]>(probe).addr() == address)
}

fn pairs() -> [(u32, u32); 8] {
    let (en, rdy) = ready_masks();
    [
        (en, rdy),
        (en, 0),
        (0, rdy),
        (0, 0),
        (u32::MAX, u32::MAX),
        (u32::MAX, 0),
        (0, u32::MAX),
        (!en, !rdy),
    ]
}

fn proves((cc, csts): (u32, u32)) -> bool {
    let (en, rdy) = ready_masks();
    cc != u32::MAX && csts != u32::MAX && cc & en == 0 && csts & rdy == 0
}

fn scripts(longest: usize) -> Vec<Vec<(u32, u32)>> {
    let pairs = pairs();
    let mut all: Vec<Vec<(u32, u32)>> = Vec::new();
    let mut last: Vec<Vec<(u32, u32)>> = vec![Vec::new()];
    for _ in 0..longest {
        let grown: Vec<Vec<(u32, u32)>> = last
            .iter()
            .flat_map(|head| {
                pairs.iter().map(move |pair| {
                    let mut script = head.clone();
                    script.push(*pair);
                    script
                })
            })
            .collect();
        all.extend(grown.iter().cloned());
        last = grown;
    }
    all
}

#[derive(Debug, Clone)]
struct Plan {
    point: Point,
    script: Vec<(u32, u32)>,
    disconnect: i32,
    detach: i32,
    failing: bool,
    brief: bool,
}

#[derive(Debug)]
struct End {
    refusal: Option<SpdkAttachError>,
    ahead: Vec<Call>,
    rollback: Vec<Call>,
    named: bool,
    read: Vec<(u32, u32)>,
    detached: Option<i32>,
    owed: usize,
    reused: Option<bool>,
    leases: u32,
    attached: bool,
    lock: Result<(), std::io::ErrorKind>,
    freed: usize,
    kept: Option<Kept>,
    again: Option<SpdkAttachError>,
    after: Vec<Call>,
    undo: Option<RegistrationStep>,
}

fn attach(
    setup: &Setup,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
) -> Option<SpdkAttachError> {
    SpdkDisk::<Scripted>::attach_restart(
        setup.host(),
        &setup.lock,
        registration,
        config,
        crate::failover::assignment_tests::record(),
        ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .err()
}

fn load(script: &mut Script, plan: &Plan) {
    script.registers.extend(plan.script.iter().copied());
    if !plan.script.iter().copied().any(proves) {
        let last = *plan.script.last().unwrap();
        script.registers.extend(std::iter::repeat_n(last, READS));
    }
    if plan.disconnect != 0 {
        script.disconnect.push_back(plan.disconnect);
    }
    if plan.detach != 0 {
        script.detach.push_back(plan.detach);
    }
    if plan.failing {
        script
            .admin_rc
            .extend(std::iter::repeat_n(-libc::ENXIO, READS));
    }
}

fn run(plan: &Plan) -> End {
    let row = usize::from(plan.point == Point::Unsupplied);
    let bdf = address();
    let setup = recorded_attach(row, Live::Recorded, &bdf);
    SCRIPT.with_borrow_mut(|script| {
        plant(plan.point, script);
        load(script, plan);
    });
    arm(plan.point);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let (before, freed) = (registration.devices(), ROLLBACK_FREED.get());
    let config = if plan.brief { brief() } else { CONFIG };
    let refusal = attach(&setup, &mut registration, config);
    let request = SCRIPT.with_borrow(|script| script.features.front().map(|owed| owed.1.addr()));
    let reused = request.map(handed_out_again);
    let log = calls();
    let rolling = |call: &Call| matches!(call, Call::Disconnect | Call::Detach);
    let from = log.iter().position(rolling).unwrap_or(log.len());
    let (named, read, detached) = SCRIPT.with_borrow(|script| {
        let controller = script.connected_ctrlr;
        let named = script.handles[from..]
            .iter()
            .all(|handle| Some(*handle) == controller);
        let read = script
            .answers
            .iter()
            .filter_map(|&(at, answer)| match answer {
                Answer::Registers(cc, csts) if at >= from => Some((cc, csts)),
                _ => None,
            })
            .collect();
        let detached = script
            .answers
            .iter()
            .rev()
            .find_map(|&(at, answer)| match answer {
                Answer::Rc(rc) if log[at] == Call::Detach => Some(rc),
                _ => None,
            });
        (named, read, detached)
    });
    let leases = registration.devices() - before;
    let held = attached().contains(&bdf);
    let lock = relocked(&setup, &bdf);
    let freed = ROLLBACK_FREED.get() - freed;
    let kept = registration.kept();
    let owed = SCRIPT.with_borrow(|script| script.features.len());
    SCRIPT.with_borrow_mut(|script| {
        script.registers.clear();
        script.disconnect.clear();
        script.detach.clear();
        script.admin_rc.clear();
        script.polling = None;
        if !held {
            plant(plan.point, script);
        }
    });
    if !held {
        arm(plan.point);
    }
    let mark = calls().len();
    let again = attach(&setup, &mut registration, brief());
    let after = calls()[mark..].to_vec();
    let watchdog = Watchdog::arm(
        Duration::from_secs(60),
        Arc::new(registration_tests::Recorder::new()),
    )
    .unwrap();
    let undo = registration
        .unregister(&watchdog)
        .err()
        .map(|retained| retained.error.step);
    End {
        refusal,
        ahead: log[..from].to_vec(),
        rollback: log[from..].to_vec(),
        named,
        read,
        detached,
        owed,
        reused,
        leases,
        attached: held,
        lock,
        freed,
        kept,
        again,
        after,
        undo,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    Released,
    Unproven,
    Undetached,
}

fn judge(plan: &Plan, end: &End) -> (Class, Vec<&'static str>) {
    let mut breaks = Vec::new();
    let named = |refusal: &SpdkAttachError| names(plan.point, plan.failing, refusal);
    if !end.refusal.as_ref().is_some_and(named) {
        breaks.push("3 the attach returns another refusal than its plant's");
    }
    let count = |call| end.rollback.iter().filter(|&&made| made == call).count();
    let (disconnects, detaches) = (count(Call::Disconnect), count(Call::Detach));
    let polls = end.read.len();
    let shape = stopped(polls, detaches > 0);
    if end.rollback != shape || disconnects != 1 || detaches > 1 || polls == 0 {
        breaks.push("1 the rollback's calls stand in another order");
    }
    let proving: Vec<bool> = end.read.iter().copied().map(proves).collect();
    let proven = proving.last() == Some(&true);
    if proving.iter().rev().skip(1).any(|&early| early) {
        breaks.push("1 a poll behind a proving read");
    }
    if detaches > 0 && !proven {
        breaks.push("1 a detach behind a read that proves nothing");
    }
    if proven && detaches == 0 {
        breaks.push("2 a proven stop with no detach");
    }
    if !end.named {
        breaks.push("4 a call of the rollback names another handle");
    }
    if detaches > 0 && end.detached != Some(plan.detach) {
        breaks.push("0 the detach answered another result than planned");
    }
    let class = match (detaches > 0, end.detached) {
        (true, Some(0)) => Class::Released,
        (true, _) => Class::Undetached,
        (false, _) => Class::Unproven,
    };
    let held = Err(std::io::ErrorKind::WouldBlock);
    let state = (end.leases, end.attached, end.lock, end.freed, end.kept);
    let whole = match class {
        Class::Released => state == (0, false, Ok(()), 1, None),
        Class::Unproven => state == (1, true, held, 0, Some(Kept::Unproven)),
        Class::Undetached => state == (1, true, held, 0, Some(Kept::Undetached)),
    };
    if !whole {
        breaks.push("2 a mixed end");
    }
    let owed = usize::from(plan.point == Point::Held && class != Class::Released);
    if end.owed != owed {
        breaks.push("2 the native layer owes another count of callbacks than the end's");
    }
    if end.reused == Some(true) {
        breaks.push(
            "2 the allocator hands out the address of a request the native layer still holds",
        );
    }
    let next = match class {
        Class::Released => {
            end.again
                .as_ref()
                .is_some_and(|refusal| names(plan.point, false, refusal))
                && end.after.contains(&Call::Connect)
                && end.after.last() == Some(&Call::Detach)
                && end.undo.is_none()
        }
        Class::Unproven | Class::Undetached => {
            end.again == Some(SpdkAttachError::AlreadyAttached)
                && end.after.is_empty()
                && end.undo == Some(RegistrationStep::DeviceStop)
        }
    };
    if !next {
        breaks.push("4 the next attach or the undo is another than the end's");
    }
    let first = plan.script.iter().copied().position(proves);
    match first {
        Some(at) if !plan.brief && (polls != at + 1 || detaches != 1) => {
            breaks.push("1 the proving read is another than the script's first");
        }
        None if class != Class::Unproven => {
            breaks.push("1 a script that proves nothing ends with a detach");
        }
        _ => {}
    }
    (class, breaks)
}

fn plans(point: Point, longest: usize) -> Vec<Plan> {
    let mut plans = Vec::new();
    for script in scripts(longest) {
        let proving = script.iter().copied().any(proves);
        for disconnect in [0, -libc::EBUSY, -libc::ENXIO, -libc::EIO] {
            for detach in [0, -libc::ENOMEM] {
                for failing in [false, true] {
                    for brief in [true, false] {
                        if !brief && (!proving || matches!(point, Point::Held | Point::Done)) {
                            continue;
                        }
                        plans.push(Plan {
                            point,
                            script: script.clone(),
                            disconnect,
                            detach,
                            failing,
                            brief,
                        });
                    }
                }
            }
        }
    }
    plans
}

fn longest() -> usize {
    std::env::var("OAR11_LONGEST")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(3)
}

fn sweep(point: Point) {
    let plans = plans(point, longest());
    let mut ends: BTreeMap<Class, usize> = BTreeMap::new();
    let mut broken: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut shown, mut reads, mut ahead) = (0, 0, BTreeMap::new());
    let mut probed = 0;
    for plan in &plans {
        let end = run(plan);
        let (class, breaks) = judge(plan, &end);
        *ends.entry(class).or_default() += 1;
        reads += end.read.len();
        probed += usize::from(end.reused.is_some());
        *ahead.entry(end.ahead.len()).or_insert(0usize) += 1;
        for name in &breaks {
            *broken.entry(*name).or_default() += 1;
        }
        if !breaks.is_empty() && shown < 3 {
            shown += 1;
            println!("OAR11 A break point={point:?} {breaks:?} plan={plan:?} end={end:?}");
        }
    }
    let of = |class| ends.get(&class).copied().unwrap_or(0);
    println!(
        "OAR11 A point={point:?} runs={} released={} unproven={} undetached={} reads={reads} probed={probed} calls_ahead={ahead:?} breaks={broken:?}",
        plans.len(),
        of(Class::Released),
        of(Class::Unproven),
        of(Class::Undetached),
    );
    assert!(broken.is_empty(), "{point:?}: {broken:?}");
}

macro_rules! points {
    ($($case:ident => $point:ident),* $(,)?) => {
        $(
            #[test]
            fn $case() {
                sweep(Point::$point);
            }
        )*
    };
}

points! {
    each_script_behind_a_namespace_the_controller_does_not_list => Absent,
    each_script_behind_another_serial => Serial,
    each_script_behind_another_model => Model,
    each_script_behind_another_pci_pair => Pci,
    each_script_behind_a_failed_capture => Capture,
    each_script_behind_no_extended_report => NoReport,
    each_script_behind_refused_limits => Limits,
    each_script_behind_a_share_that_does_not_fit => Share,
    each_script_behind_another_sector_size => Sector,
    each_script_behind_another_capacity => Capacity,
    each_script_behind_an_unsupplied_device => Unsupplied,
    each_script_behind_a_held_host_identifier_command => Held,
    each_script_behind_a_held_command_that_completes_inside_the_rollback => Done,
    each_script_behind_a_refused_host_identifier_submit => Submit,
    each_script_behind_a_host_identifier_error_status => Status,
    each_script_behind_another_host_identifier => Other,
    each_script_behind_a_namespace_that_changed => Changed,
    each_script_behind_no_queue_pair => Qpair,
}

type Defect = (&'static str, bool, fn(&mut crate::bind::NvmeBinding));

const DEFECTS: [Defect; 12] = [
    ("nsid 0", true, |nvme| nvme.nsid = 0),
    ("nsid 0xffffffff", true, |nvme| nvme.nsid = u32::MAX),
    ("sector 0", true, |nvme| nvme.sector_size = 0),
    ("sector 256", true, |nvme| nvme.sector_size = 256),
    ("sector 520", true, |nvme| nvme.sector_size = 520),
    ("sector 8192", true, |nvme| nvme.sector_size = 8192),
    ("capacity 0", true, |nvme| nvme.capacity = 0),
    ("capacity of one sector", true, |nvme| {
        nvme.capacity = u64::from(nvme.sector_size);
    }),
    ("capacity no multiple", true, |nvme| nvme.capacity += 1),
    ("nsid 2", false, |nvme| nvme.nsid = 2),
    ("sector 1024", false, |nvme| nvme.sector_size = 1024),
    ("capacity one unit more", false, |nvme| {
        nvme.capacity += 4096
    }),
];

const ENTRIES: [&str; 5] = [
    "restart",
    "fresh",
    "inspection",
    "single restart",
    "single fresh",
];

fn entered<'l>(
    entry: &str,
    setup: &'l Setup,
    registration: &mut ArenaRegistration<'_>,
) -> Result<SpdkDisk<'l, Scripted>, String> {
    let (host, lock) = (setup.host(), &setup.lock);
    let mappings = lock.mappings().unwrap();
    let nvme = mappings.nvme.as_ref().unwrap();
    let record = crate::failover::assignment_tests::record();
    let told = |error: SpdkAttachError| format!("{error:?}");
    match entry {
        "restart" => SpdkDisk::attach_restart(host, lock, registration, CONFIG, record, limits())
            .map_err(told),
        "fresh" => {
            SpdkDisk::attach(host, lock, &Placement, registration, CONFIG, limits()).map_err(told)
        }
        "inspection" => {
            let provenance = crate::storage::Provenance {
                instance: &mappings.instance,
                boot: &mappings.boot,
            };
            SpdkDisk::inspect(host, lock, registration, CONFIG, provenance, nvme, limits())
                .map(super::super::connect::Inspected::into_disk)
                .map_err(told)
        }
        "single restart" => {
            let held = (record, Reach::Instance, nvme);
            SpdkDisk::attach_single_restart(host, lock, registration, CONFIG, held, limits())
                .map_err(told)
        }
        _ => {
            admit_fresh(host, lock, &Placement, CONFIG, Reach::Attached)
                .map_err(|error| format!("at the admission: {error:?}"))?;
            let admitted = lock
                .prepare_authority(host, &Placement)
                .map_err(|error| format!("at the second admission: {error:?}"))?;
            let reach = (admitted, Reach::Attached);
            SpdkDisk::attach_single_fresh(
                host,
                lock,
                &Placement,
                registration,
                CONFIG,
                reach,
                limits(),
            )
            .map_err(|error| format!("behind the admission: {error:?}"))
        }
    }
}

#[test]
fn a_record_the_rules_refuse_costs_nothing_at_each_entry() {
    use super::super::connect_tests::lock_entry_stands;
    let (mut reached, mut unwritten) = (0, 0);
    for entry in ENTRIES {
        for (name, refused, defect) in DEFECTS {
            let bdf = address();
            let _assumed = match entry {
                "single restart" => Some(assume_supplies(DeviceKind::Nvme)),
                "single fresh" => Some(assume_supplies(DeviceKind::Hdd)),
                _ => None,
            };
            let setup = match entry {
                "single restart" => recorded_attach(1, Live::Recorded, &bdf),
                "single fresh" => recorded_owner_attach(3, &bdf),
                _ => recorded_attach(0, Live::Recorded, &bdf),
            };
            let mut mappings = setup.lock.mappings().unwrap();
            defect(mappings.nvme.as_mut().unwrap());
            if let Err(error) = mappings.write(&setup.state.join("mappings")) {
                unwritten += 1;
                println!(
                    "OAR11 C entry={entry:?} defect={name:?} the mappings writer refuses it: {error}"
                );
                continue;
            }
            let (env, arena) = (Environment::detached(), registration_tests::new_arena());
            let mut registration = registration_tests::ready(&env, &arena);
            let before = (calls().len(), registration.devices());
            let result = entered(entry, &setup, &mut registration);
            let log = calls()[before.0..].to_vec();
            let connected = log.contains(&Call::Connect);
            let told = match &result {
                Ok(_) => "attached".to_owned(),
                Err(told) => told.clone(),
            };
            let attaches = result.is_ok();
            drop(result);
            let facts = (
                log.len(),
                lock_entry_stands(&setup, &bdf),
                relocked(&setup, &bdf),
                attached().contains(&bdf),
                registration.devices() - before.1,
            );
            println!(
                "OAR11 C entry={entry:?} defect={name:?} refusal={told} connect={connected} calls,claim,lock,attached,count={facts:?}"
            );
            if refused {
                assert_eq!(
                    facts,
                    (0, false, Ok(()), false, 0),
                    "{entry} {name}: {told}"
                );
            } else if connected && !attaches {
                reached += 1;
                assert_eq!(log.last(), Some(&Call::Detach), "{entry} {name}: {told}");
                assert_eq!(
                    (facts.2, facts.3, facts.4),
                    (Ok(()), false, 0),
                    "{entry} {name}: {told}"
                );
            }
        }
    }
    println!("OAR11 C reached={reached} unwritten={unwritten}");
}
