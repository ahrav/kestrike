use super::super::disk::{Disk, QuiesceStatus, RefusalReason};
use super::disk::SpdkDisk;
use super::disk_tests::{Call, Kind, SCRIPT, Scripted, calls};
use super::pairs_tests::{driver, limits_of, named_from, of_kind, pick, submit_at};
use crate::bind::DeviceKind;
use crate::storage::ControllerEvent;

const PAGE: usize = 4096;

struct Turn {
    picked: Vec<usize>,
    rung: Vec<usize>,
    sent: u32,
    waiting: usize,
}

fn unrung(from: usize, each: bool) -> (usize, usize) {
    let made = calls();
    SCRIPT.with_borrow(|script| {
        let log: Vec<(Call, usize)> = (made.iter().copied())
            .zip(script.handles.iter().copied())
            .skip(from)
            .collect();
        let submits = |&&(call, _): &&(Call, usize)| call == Call::Submit;
        let rung = |at: usize| {
            let later = |&(call, pair): &(Call, usize)| call == Call::Poll && pair == log[at].1;
            log[at + 1..].iter().any(later)
        };
        let waits = |at: usize| log[at].0 == Call::Submit && !each && !rung(at);
        let open = (0..log.len()).filter(|&at| waits(at));
        (log.iter().filter(submits).count(), open.count())
    })
}

fn turn(
    disk: &mut SpdkDisk<'_, Scripted>,
    pages: &mut [u8],
    offers: &[(Kind, u64, u64)],
    (rings, each): (bool, bool),
) -> Turn {
    let began = calls().len();
    let _ = pick(disk, 8);
    let picked = named_from(Call::Poll, began);
    for &(kind, token, unit) in offers {
        assert_eq!(submit_at(disk, kind, (token, unit), pages), Ok(()));
    }
    let offered = calls().len();
    let sent = match rings {
        true => disk.ring(),
        false => 0,
    };
    let (submitted, open) = unrung(began, each);
    Turn {
        picked,
        rung: named_from(Call::Poll, offered),
        sent,
        waiting: offers.len() - submitted + open,
    }
}

fn stalled(case: &str, kind: DeviceKind, pages: &mut [u8]) -> SpdkDisk<'static, Scripted> {
    let disk = driver(case, limits_of(8, 10, 2), 2, pages);
    SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 16]));
    of_kind(disk, kind)
}

fn turns(rings: bool) {
    use Kind::{Read, Write};
    for kind in [DeviceKind::Nvme, DeviceKind::Ebs] {
        // On `DeviceKind::Nvme`, each submit rings the doorbell. On `DeviceKind::Ebs`, `ring()` polls each pair that received a command in the turn.
        let each = kind == DeviceKind::Nvme;
        let polls = |pairs: &'static [usize]| if each { &[][..] } else { pairs };
        let mut pages = vec![0u8; 8 * PAGE];
        let case = format!("scripted:ring-turns-{kind}-{rings}");
        let mut disk = stalled(&case, kind, &mut pages);
        let offers = [(Write, 0, 30), (Read, 1, 0), (Read, 2, 8)];
        let first = turn(&mut disk, &mut pages, &offers, (rings, each));
        assert_eq!(
            first.waiting, 0,
            "{kind}: a staged command waits for the next turn's pick"
        );
        assert_eq!(
            (first.picked.len(), &first.rung[..], first.sent),
            (0, polls(&[0, 1]), 3),
            "{kind}: the polls behind the turn's last offer, for its three commands"
        );
        let empty = turn(&mut disk, &mut pages, &[], (rings, each));
        assert_eq!(
            (empty.picked.len(), empty.rung.len(), empty.sent),
            (2, 0, 0),
            "{kind}: a turn that offers nothing rings no pair, with three commands still out"
        );
        let third = turn(&mut disk, &mut pages, &[(Write, 3, 31)], (rings, each));
        assert_eq!(third.waiting, 0, "{kind}");
        assert_eq!(
            (&third.rung[..], third.sent),
            (polls(&[0]), 1),
            "{kind}: the pair that took the write is rung for that write alone"
        );
        let mark = calls().len();
        assert_eq!(
            (disk.ring(), calls().len()),
            (0, mark),
            "{kind}: a second ring makes no native call"
        );
        SCRIPT.with_borrow_mut(|script| script.finished.clear());
        let mut reported = pick(&mut disk, 8);
        reported.sort_unstable();
        assert_eq!(
            reported,
            [0, 1, 2, 3],
            "{kind}: each command is reported once"
        );
    }
}

#[test]
fn a_turn_s_commands_are_rung_once_behind_its_last_offer_by_a_poll_on_ebs_and_by_their_submits_on_nvme()
 {
    turns(true);
}

#[test]
#[should_panic(expected = "a staged command waits for the next turn's pick")]
fn negative_control_a_turn_that_ends_with_no_ring_leaves_its_commands_to_the_next_turn_s_pick() {
    turns(false);
}

#[test]
fn a_pick_reports_what_an_ebs_ring_s_poll_reaped_with_no_poll_of_its_own_and_polls_behind_an_nvme_ring()
 {
    for kind in [DeviceKind::Ebs, DeviceKind::Nvme] {
        let mut pages = vec![0u8; 4 * PAGE];
        let case = format!("scripted:ring-reaped-{kind}");
        let disk = driver(&case, limits_of(8, 10, 2), 2, &mut pages);
        let mut disk = of_kind(disk, kind);
        assert_eq!(
            submit_at(&mut disk, Kind::Write, (0, 30), &mut pages),
            Ok(())
        );
        assert_eq!(submit_at(&mut disk, Kind::Read, (1, 0), &mut pages), Ok(()));
        let began = calls().len();
        assert_eq!(disk.ring(), 2, "{kind}");
        let mark = calls().len();
        let rung = named_from(Call::Poll, began).len();
        let mut reported = pick(&mut disk, 8);
        reported.sort_unstable();
        assert_eq!(reported, [0, 1], "{kind}");
        let picked = named_from(Call::Poll, mark).len();
        let polls = match kind {
            DeviceKind::Nvme => (0, 2),
            _ => (2, 0),
        };
        assert_eq!(
            (rung, picked),
            polls,
            "{kind}: the polls of the ring and of the pick behind it"
        );
    }
}

#[test]
fn a_ring_whose_poll_fails_turns_the_driver_gone_and_a_stopping_driver_rings_nothing() {
    let mut pages = vec![0u8; 4 * PAGE];
    let mut disk = stalled("scripted:ring-failed", DeviceKind::Ebs, &mut pages);
    assert_eq!(
        submit_at(&mut disk, Kind::Write, (0, 30), &mut pages),
        Ok(())
    );
    SCRIPT.with_borrow_mut(|script| script.poll.extend([(-libc::ENXIO, true)]));
    assert_eq!(disk.ring(), 1);
    assert!(disk.lost());
    assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
    assert_eq!(
        submit_at(&mut disk, Kind::Write, (1, 31), &mut pages),
        Err(RefusalReason::DeviceGone)
    );
    let mark = calls().len();
    assert_eq!((disk.ring(), calls().len()), (0, mark), "a gone driver");
    let mut disk = stalled("scripted:ring-stopping", DeviceKind::Nvme, &mut pages);
    assert_eq!(submit_at(&mut disk, Kind::Read, (0, 0), &mut pages), Ok(()));
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    let mark = calls().len();
    assert_eq!(disk.ring(), 0);
    let polled = named_from(Call::Poll, mark);
    assert!(
        polled.is_empty(),
        "a stopping driver polls no pair: {polled:?}"
    );
    assert_eq!(SCRIPT.with_borrow(|script| script.submits.len()), 0);
}
