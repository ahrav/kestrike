//! The retry walk models one `busy` retry of a `Start` and of a `Rollback` under the send rule of step 2 of the
//! wave and the rollback runbook. The retry reads both history lists again under a hold before it sends. It
//! withholds the resend when either history records a write above the target's corresponding read limit, even
//! if the writer no longer appears in `reported`. When the held read passes both history checks, the retry
//! resends the command exactly once.
//!
//! `RULE_MARKS` links the modeled send rule to its wave and rollback table entries.

use super::table;
use super::walking::marks;

const RULE_MARKS: [(&str, &str); 5] = [
    (
        "a_committed_wave_reads_its_list_again_ahead_of_each_send",
        "before each send of a `Start`, the first included, read step 1's two lists again and apply its stops",
    ),
    (
        "a_committed_wave_reads_its_list_again_ahead_of_each_send",
        "release it on its evidence or by step 7, then send again behind the action's read of the two lists",
    ),
    (
        "a_committed_rollback_reads_its_two_lists_again_ahead_of_each_send",
        "before each send of the rollback, the first included, read step 1's two lists again and apply its stops",
    ),
    (
        "a_committed_rollback_reads_its_two_lists_again_ahead_of_each_send",
        "then send the rollback again behind the action's read of the two lists",
    ),
    (
        "a_committed_rollback_reads_its_two_lists_again_ahead_of_each_send",
        "return Decision::Refused(Reason::Busy);",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Start,
    Rollback,
}

/// A reason step 2 withholds a send: the hold is absent, a list is unreadable, a build of the store list
/// declares writes of a volume format above the target's volume read range, or a build of the attach list
/// declares writes of a root version above the target's recovery block read range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Unheld,
    Unread,
    VolumeFormat,
    RootVersion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Accepted,
    Busy,
    Incompatible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    HeldRead,
    Send(Command),
    Decided(Decision),
    Withheld(Stop),
}

#[derive(Clone, Copy)]
struct Target {
    volume_reads: u8,
    root_reads: u16,
}

/// Each history entry records one build's highest declared write version; `None` is a list that cannot be read.
/// Each `reported` pair gives a freshly reported build's highest declared volume-format and root-version writes,
/// in that order.
struct Zone {
    store_history: Option<Vec<u8>>,
    attach_history: Option<Vec<u16>>,
    reported: Vec<(u8, u16)>,
    hold_stands: bool,
    other_unreleased: bool,
}

fn stop(zone: &Zone, target: Target) -> Option<Stop> {
    let (Some(store), Some(attach)) = (&zone.store_history, &zone.attach_history) else {
        return Some(Stop::Unread);
    };
    if store.iter().any(|&writes| writes > target.volume_reads) {
        return Some(Stop::VolumeFormat);
    }
    if attach.iter().any(|&writes| writes > target.root_reads) {
        return Some(Stop::RootVersion);
    }
    None
}

/// The gate's format check over the reported builds runs ahead of its `busy` check.
fn decide(zone: &Zone, target: Target) -> Decision {
    let unread =
        |&(volume, root): &(u8, u16)| volume > target.volume_reads || root > target.root_reads;
    if zone.reported.iter().any(unread) {
        return Decision::Incompatible;
    }
    if zone.other_unreleased {
        return Decision::Busy;
    }
    Decision::Accepted
}

fn attempt(
    zone: &Zone,
    target: Target,
    command: Command,
    log: &mut Vec<Event>,
) -> Option<Decision> {
    if !zone.hold_stands {
        log.push(Event::Withheld(Stop::Unheld));
        return None;
    }
    log.push(Event::HeldRead);
    if let Some(stop) = stop(zone, target) {
        log.push(Event::Withheld(stop));
        return None;
    }
    log.push(Event::Send(command));
    let decision = decide(zone, target);
    log.push(Event::Decided(decision));
    Some(decision)
}

/// `wait` models zone changes between a `Busy` response and release of the competing action.
fn walk(
    zone: &mut Zone,
    target: Target,
    command: Command,
    wait: impl FnOnce(&mut Zone),
) -> Vec<Event> {
    let mut log = Vec::new();
    if attempt(zone, target, command, &mut log) == Some(Decision::Busy) {
        wait(zone);
        if !zone.other_unreleased {
            attempt(zone, target, command, &mut log);
        }
    }
    log
}

fn busy_zone() -> (Zone, Target) {
    let zone = Zone {
        store_history: Some(vec![3]),
        attach_history: Some(vec![0x8004]),
        reported: vec![(3, 0x8004)],
        hold_stands: true,
        other_unreleased: true,
    };
    let target = Target {
        volume_reads: 3,
        root_reads: 0x8005,
    };
    (zone, target)
}

fn sends(log: &[Event]) -> usize {
    log.iter()
        .filter(|event| matches!(event, Event::Send(_)))
        .count()
}

#[test]
fn a_busy_retry_reads_both_lists_again_and_withholds_the_resend_a_writer_of_the_wait_stops() {
    for command in [Command::Start, Command::Rollback] {
        let (mut zone, target) = busy_zone();
        let log = walk(&mut zone, target, command, |zone| {
            zone.store_history
                .as_mut()
                .expect("the store list is readable")
                .push(4);
            zone.other_unreleased = false;
        });
        assert_eq!(
            log,
            [
                Event::HeldRead,
                Event::Send(command),
                Event::Decided(Decision::Busy),
                Event::HeldRead,
                Event::Withheld(Stop::VolumeFormat),
            ],
            "{command:?}"
        );
        assert_eq!(sends(&log), 1, "{command:?}");
        assert_eq!(decide(&zone, target), Decision::Accepted, "{command:?}");
    }
}

#[test]
fn a_busy_retry_behind_clear_lists_resends_exactly_once() {
    for command in [Command::Start, Command::Rollback] {
        let (mut zone, target) = busy_zone();
        let log = walk(&mut zone, target, command, |zone| {
            zone.other_unreleased = false;
        });
        assert_eq!(
            log,
            [
                Event::HeldRead,
                Event::Send(command),
                Event::Decided(Decision::Busy),
                Event::HeldRead,
                Event::Send(command),
                Event::Decided(Decision::Accepted),
            ],
            "{command:?}"
        );
        assert_eq!(sends(&log), 2, "{command:?}");
    }
}

/// The walk fails when a rollback word table case lacks its expected send-rule excerpt.
#[test]
fn the_send_rule_of_the_walk_stands_in_the_word_rows() {
    let rollback = table("RB-rollback").unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    for (case, rule) in RULE_MARKS {
        let held = rollback
            .rows()
            .iter()
            .filter(|row| row.case() == case)
            .flat_map(marks)
            .any(|mark| mark.contains(rule));
        assert!(held, "no mark of the case {case} holds {rule:?}");
    }
}
