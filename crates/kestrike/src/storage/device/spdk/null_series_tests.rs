use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use super::attach_tests::CONFIG;
use super::connect::{HELD, attach_or_hold, stop};
use super::connect_tests::isolated;
use super::disk::{SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use super::disk_tests::{Call, SCRIPT, Scripted, calls, ready_masks};
use crate::bind::authority_tests::Placement;
use crate::native::{Environment, registration_tests};
use crate::storage::ReservationLimits;
use crate::storage::device::{DeviceClaim, Live, recorded_attach};

const READS: usize = 4096;
const KEPT: &str = "kestrike: the refused attach kept the controller attached";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Stopped,
    NullStood,
    NullRose,
    NullFell,
    Rose,
    Refused,
    Unproven,
    Undetached,
}

const ENDS: [End; 8] = [
    End::Stopped,
    End::NullStood,
    End::NullRose,
    End::NullFell,
    End::Rose,
    End::Refused,
    End::Unproven,
    End::Undetached,
];

impl End {
    fn returns(self) -> bool {
        matches!(
            self,
            End::Stopped | End::NullStood | End::Rose | End::Refused
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Share,
    Own,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    Parked {
        why: String,
        attached: bool,
        claimed: bool,
        detaches: usize,
    },
    Returned {
        refused: Option<SpdkAttachError>,
        leases: u32,
        attached: bool,
        claimed: bool,
        detaches: usize,
        stopped: Option<(bool, bool)>,
    },
    Unjudged,
}

fn detaches() -> usize {
    calls().iter().filter(|&&made| made == Call::Detach).count()
}

fn sequences(seed: u64) -> Vec<Vec<End>> {
    fn grow(prefix: &[End], count: u64, all: &mut Vec<Vec<End>>) {
        for end in ENDS {
            if end == End::NullFell && count == 0 {
                continue;
            }
            let mut next = prefix.to_vec();
            next.push(end);
            all.push(next.clone());
            if end.returns() && next.len() < 3 {
                grow(&next, count + u64::from(end == End::Rose), all);
            }
        }
    }
    let mut all = Vec::new();
    grow(&[], seed, &mut all);
    all
}

fn expected(form: Form, ends: &[End]) -> (Vec<Seen>, Option<(bool, bool)>) {
    let share = form == Form::Share;
    let parked = |refusal: SpdkAttachError, kept: &str, detaches: usize| Seen::Parked {
        why: format!("attach: {refusal}\n{KEPT}{kept}"),
        attached: true,
        claimed: true,
        detaches,
    };
    let returned = |refused: Option<SpdkAttachError>, detaches: usize| Seen::Returned {
        leases: u32::from(refused.is_none()),
        attached: refused.is_none(),
        claimed: share || refused.is_none(),
        refused,
        detaches,
        stopped: None,
    };
    let seen = ends
        .iter()
        .map(|end| match end {
            End::Stopped => match returned(None, 1) {
                Seen::Returned {
                    refused,
                    leases,
                    attached,
                    claimed,
                    detaches,
                    ..
                } => Seen::Returned {
                    refused,
                    leases,
                    attached,
                    claimed,
                    detaches,
                    stopped: Some((false, share)),
                },
                other => other,
            },
            End::NullStood => returned(Some(SpdkAttachError::Connect), 0),
            End::NullRose | End::NullFell => {
                parked(SpdkAttachError::Connect, " with its stop unproven", 0)
            }
            End::Rose => Seen::Unjudged,
            End::Refused => returned(Some(SpdkAttachError::Capture), 1),
            End::Unproven => parked(SpdkAttachError::Capture, " with its stop unproven", 0),
            End::Undetached => parked(SpdkAttachError::Capture, " behind a refused detach", 1),
        })
        .collect();
    let last = ends.last().is_some_and(|end| end.returns());
    (seen, last.then_some((false, true)))
}

fn brief() -> SpdkConfig {
    SpdkConfig {
        timeout_admin_us: 1,
        ..CONFIG
    }
}

type Ran = (Vec<Seen>, Option<(bool, bool)>);

fn ran(bdf: String, form: Form, seed: u64, ends: Vec<End>) -> Ran {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (ending, ended) = mpsc::channel();
    let (log, address) = (seen.clone(), bdf.clone());
    std::thread::spawn(move || {
        let setup = recorded_attach(0, Live::Recorded, &address);
        let pair = crate::failover::assignment_tests::record().pair();
        let nvme = setup.lock.mappings().unwrap().nvme.unwrap();
        let host = setup.host().clone();
        let claimed = {
            let (host, nvme) = (host.clone(), nvme.clone());
            move || DeviceClaim::acquire(&host, &nvme).is_err()
        };
        let (controller, namespace) = SCRIPT.with_borrow_mut(|script| {
            script.feature_host_id = pair.exhid.bytes();
            script.kept = seed;
            (script.controller.clone(), script.namespace_data.clone())
        });
        let run = (form == Form::Share).then(|| DeviceClaim::acquire(&host, &nvme).unwrap());
        let (parking, parked, at_park, park_address) = (
            ending.clone(),
            log.clone(),
            claimed.clone(),
            address.clone(),
        );
        let before_park = Arc::new(Mutex::new(0));
        let since = before_park.clone();
        HELD.set(Some(Box::new(move |why: &str| {
            parked.lock().unwrap().push(Seen::Parked {
                why: why.to_owned(),
                attached: attached().contains(&park_address),
                claimed: at_park(),
                detaches: detaches() - *since.lock().unwrap(),
            });
            parking.send(None).unwrap();
        })));
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
        for end in ends {
            SCRIPT.with_borrow_mut(|script| {
                script.controller = controller.clone();
                script.namespace_data = namespace.clone();
                script.keeps = false;
                script.registers.clear();
                script.detach.clear();
                match end {
                    End::Stopped | End::Rose => {}
                    End::NullStood | End::NullFell => script.controller = None,
                    End::NullRose => (script.controller, script.keeps) = (None, true),
                    End::Refused => script.namespace_data = None,
                    End::Unproven => {
                        script.namespace_data = None;
                        (script.registers).extend(std::iter::repeat_n(ready_masks(), READS));
                    }
                    End::Undetached => {
                        script.namespace_data = None;
                        script.detach.push_back(-libc::ENOMEM);
                    }
                }
            });
            match end {
                End::NullFell => Scripted::on_connect(Box::new(|| {
                    SCRIPT.with_borrow_mut(|script| script.kept -= 1);
                })),
                End::Rose => Scripted::on_connect(Box::new(|| {
                    SCRIPT.with_borrow_mut(|script| script.kept += 1);
                })),
                _ => {}
            }
            let config = if end == End::Unproven {
                brief()
            } else {
                CONFIG
            };
            let (leased, made) = (registration.devices(), detaches());
            *before_park.lock().unwrap() = made;
            let claim = run.as_ref().map(|run| run.share().unwrap());
            let attach = attach_or_hold(&mut registration, |registration| {
                SpdkDisk::<Scripted>::attach_mapped(
                    &host,
                    &setup.lock,
                    &Placement,
                    registration,
                    config,
                    (Some(limits), &nvme, claim),
                )
            });
            let leases = registration.devices() - leased;
            let (was_attached, was_claimed) = (attached().contains(&address), claimed());
            let (refused, stopped) = match attach {
                Ok(disk) => {
                    drop(
                        stop(disk, registration, Duration::from_secs(5)).expect("the proven stop"),
                    );
                    registration = registration_tests::ready(&env, &arena);
                    (None, Some((attached().contains(&address), claimed())))
                }
                Err(refused) => (Some(refused), None),
            };
            let returned = Seen::Returned {
                refused,
                leases,
                attached: was_attached,
                claimed: was_claimed,
                detaches: detaches() - made,
                stopped,
            };
            log.lock().unwrap().push(returned);
        }
        drop(run);
        ending
            .send(Some((attached().contains(&address), !claimed())))
            .unwrap();
    });
    let last = ended
        .recv_timeout(Duration::from_secs(60))
        .unwrap_or_else(|error| panic!("{bdf}: {error}"));
    let seen = seen.lock().unwrap().clone();
    (seen, last)
}

fn series(form: Form, seed: u64, bus: usize, totals: [usize; 3]) {
    let all = sequences(seed);
    let (mut attaches, mut parks) = (0, 0);
    let mut rose = std::collections::BTreeMap::new();
    for (index, ends) in all.iter().enumerate() {
        let bdf = format!(
            "0000:{:02x}:{:02x}.{}",
            bus + index / 256,
            (index / 8) % 32,
            index % 8
        );
        let (seen, last) = ran(bdf.clone(), form, seed, ends.clone());
        let judged: Vec<Seen> = (seen.iter().zip(ends))
            .map(|(seen, end)| match end {
                End::Rose => {
                    *rose.entry(format!("{seen:?}")).or_insert(0_usize) += 1;
                    Seen::Unjudged
                }
                _ => seen.clone(),
            })
            .collect();
        assert_eq!(
            (judged, last),
            expected(form, ends),
            "{form:?} from a count of {seed}: {ends:?} at {bdf}"
        );
        attaches += seen.len();
        parks += usize::from(last.is_none());
    }
    println!(
        "series {form:?} seed {seed}: a connect that answers a controller while the count rises: {rose:?}"
    );
    assert_eq!(
        [all.len(), attaches, parks],
        totals,
        "sequences, attaches and parks of {form:?} from a count of {seed}"
    );
}

const FROM_0: [usize; 3] = [155, 422, 71];
const FROM_1: [usize; 3] = [168, 456, 84];

#[test]
fn every_order_of_the_attach_s_ends_under_a_share_of_one_claim_from_a_count_of_0() {
    isolated(
        "storage::device::spdk::null_series_tests::every_order_of_the_attach_s_ends_under_a_share_of_one_claim_from_a_count_of_0",
        || series(Form::Share, 0, 0x60, FROM_0),
    );
}

#[test]
fn every_order_of_the_attach_s_ends_under_a_share_of_one_claim_from_a_count_of_1() {
    isolated(
        "storage::device::spdk::null_series_tests::every_order_of_the_attach_s_ends_under_a_share_of_one_claim_from_a_count_of_1",
        || series(Form::Share, 1, 0x62, FROM_1),
    );
}

#[test]
fn every_order_of_the_attach_s_ends_under_its_own_claim_from_a_count_of_0() {
    isolated(
        "storage::device::spdk::null_series_tests::every_order_of_the_attach_s_ends_under_its_own_claim_from_a_count_of_0",
        || series(Form::Own, 0, 0x64, FROM_0),
    );
}

#[test]
fn every_order_of_the_attach_s_ends_under_its_own_claim_from_a_count_of_1() {
    isolated(
        "storage::device::spdk::null_series_tests::every_order_of_the_attach_s_ends_under_its_own_claim_from_a_count_of_1",
        || series(Form::Own, 1, 0x66, FROM_1),
    );
}
