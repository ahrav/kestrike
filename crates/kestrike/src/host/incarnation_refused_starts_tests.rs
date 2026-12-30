//! One run from a refused start to the start that serves, under the supervisor's shipped rules.

use std::path::Path;

use super::{Drive, Fetched, Handed, SessionState, World, incarnation};
use crate::bind::supervise::POLICY;
use crate::failover::report::Ended as Label;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::config::tests::{Scratch, VALID, edited};
use crate::host::incarnation::{Opening, Stopped};
use crate::host::keys::PrincipalKeys;
use crate::host::link::Link;
use crate::host::supervise::{Core, Event, Output};
use crate::host::time_namespace::Source;
use crate::net::owner_tests::PRINCIPALS;
use crate::storage::{HostIdFailure, SpdkAttachError};

/// The device step a start is refused at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// The install's Host Identifier command outlasts the driver's admin timeout.
    HostId,
    /// The self Preempt-and-Abort passes its deadline.
    Preempt,
}

const KEY: [u8; crate::net::KEY_LEN] = [0x53; crate::net::KEY_LEN];

/// The text of `name`, a file of the crate that ships the owner program.
fn shipped(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike-aws")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"))
}

/// The settings of `key` in the unit that ships with the owner program, read from its file.
fn unit(key: &str) -> Vec<String> {
    let text = shipped("kestrike-owner@.service");
    let prefix = format!("{key}=");
    let lines = text.lines().filter_map(|line| line.strip_prefix(&prefix));
    lines.map(str::to_owned).collect()
}

/// The status with which the owner program's `run` ends an exit that holds, read from the program's table of
/// its ends: this crate cannot call the program's own function.
fn held_status() -> i32 {
    let table = shipped("src/bin/kestrike-owner/run/exits.rs");
    assert!(
        table.contains("(Exit::Held { .. }, _) => Self::Held,"),
        "a hold ends the run as `End::Held`"
    );
    let held = table.lines().find_map(|line| {
        let status = line.trim().strip_prefix("Held = ")?;
        status.strip_suffix(',')?.parse().ok()
    });
    held.expect("the table states the status of `End::Held`")
}

/// One run from each refusal of a start to the start that serves a hit, with nobody's act between them.
///
/// A warm volume's owner restarts under the supervisor's core and the shell's policy, in simulated time. Six
/// starts in a row are refused at one device step: the install's Host Identifier command outlasts the admin
/// timeout, or the self Preempt-and-Abort passes its deadline. Each refused start ends held with its cause in
/// its open, hands its custody to the caller's stop, the driver or the table that still owns the preempt, and
/// that stop is proven. The exit's label is `held`, the owner program ends such a run with status 4, and the
/// unit that ships restarts on every status but the two it lists, with no limit on its starts: both are read
/// from their files. The core answers each end with a backoff of 1, 2, 4 and then 8 seconds and starts the
/// next incarnation at its end. The seventh start meets a device that answers, opens warm and serves a
/// client's GET as a hit.
///
/// A core that held the volume after some count of refusals starts no seventh incarnation. A hold whose
/// status the unit lists under `RestartPreventExitStatus` would end the supervision at the first refusal.
#[test]
fn a_start_refused_at_its_host_id_step_or_at_its_preempt_is_started_again_until_one_serves_a_hit() {
    assert_eq!(unit("Restart"), ["always"]);
    assert_eq!(unit("StartLimitIntervalSec"), ["0"], "no limit of starts");
    let prevented = unit("RestartPreventExitStatus");
    let [prevented] = &prevented[..] else {
        panic!("one list of the statuses that prevent a restart: {prevented:?}");
    };
    let prevented: Vec<i32> = (prevented.split(' '))
        .map(|status| status.parse().expect("a status"))
        .collect();
    assert!(
        !prevented.contains(&held_status()),
        "a held run's status {} prevents no restart: {prevented:?}",
        held_status()
    );

    let principal = PRINCIPALS[0].to_string();
    let scratch = Scratch::new("refused-starts-keys");
    let digits: String = KEY.iter().map(|byte| format!("{byte:02x}")).collect();
    let keys = scratch.file(
        "owner.keys",
        format!("{principal}={digits}\n").as_bytes(),
        0o600,
    );
    let client = format!("{principal}@10.0.0.11:4100");
    let edits = [
        ("keys", keys.to_str()),
        ("client.0", Some(&*client)),
        ("client.1", None),
        ("put", Some(&*principal)),
    ];
    let text = (edits.iter()).fold(VALID.to_owned(), |text, (key, value)| {
        edited(&text, key, *value)
    });
    let conf = scratch.file("owner.conf", text.as_bytes(), 0o600);
    let loaded = PrincipalKeys::of(&Config::load(&conf).expect("a configuration")).expect("keys");

    const REFUSALS: u32 = 6;
    const SECOND: u64 = 1_000_000;
    for refused in [Refused::HostId, Refused::Preempt] {
        let world = World::warm(false);
        let mut core = Core::new(POLICY, None, &Source::INITIAL).expect("the initial namespace");
        let (mut now_us, mut status, mut waits) = (SECOND, None, Vec::new());
        for start in 1..=REFUSALS + 1 {
            let begun = core.step(Event::Tick { now_us });
            let Some(Output::Start {
                incarnation: number,
                ended,
                ..
            }) = begun
            else {
                panic!("{refused:?}: the core starts incarnation {start} at {now_us}");
            };
            let refuses = start <= REFUSALS;
            // A device that answers one reservation command, the first Report, leaves the preempt unanswered.
            world.registry.borrow_mut().budget =
                (refuses && refused == Refused::Preempt).then_some(1);
            let timeout = SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Timeout);
            let link = Link::default();
            let ran = loaded.with_view(|keys| {
                let drive = Drive {
                    keyed: Some((keys, KEY)),
                    unready: (refuses && refused == Refused::HostId).then_some(timeout),
                    stops_table: true,
                    ended,
                    recovery: status.take().unwrap_or(Drive::plain().recovery),
                    ..Drive::plain()
                };
                incarnation(&world, &link, drive)
            });
            status = Some(ran.status);
            let ending = ran.ending.expect("a restart role runs its sequence");
            if !refuses {
                assert!(
                    matches!(ending.open, Opening::Warm(..)),
                    "{:?}",
                    ending.open
                );
                assert_eq!(ending.exit, Exit::Stopped, "{refused:?}");
                assert_eq!(
                    ran.client,
                    Some((SessionState::Active, Some(Fetched::Complete))),
                    "{refused:?}: the start that passes serves the client's GET as a hit"
                );
                break;
            }
            let (cause, custody) = match refused {
                Refused::HostId => (
                    "SpdkAttachError::HostIdUnconfirmed failure=Timeout",
                    Handed::Driver,
                ),
                Refused::Preempt => (
                    "restart::Check::Preempt failed=Failed(None) deadline=passed",
                    Handed::Table,
                ),
            };
            let Opening::Refused(open) = &ending.open else {
                panic!("{refused:?}: start {start} opened {:?}", ending.open);
            };
            assert_eq!(open.to_string(), cause, "{refused:?}: start {start}");
            assert!(
                matches!(ending.exit, Exit::Held { .. }),
                "{refused:?}: start {start} ended {:?}",
                ending.exit
            );
            assert_eq!(
                (ran.custody, ending.stopped),
                (Some(custody), Stopped::Custody(Ok(()))),
                "{refused:?}: the stop behind refused start {start} is proven"
            );
            assert_eq!(Label::from(&ending.exit), Label::Held);
            // The run ends one second behind its start, and the core answers its end with the backoff.
            now_us += SECOND;
            let mut output = core.step(Event::End {
                incarnation: number,
                now_us,
                label: Some(Label::from(&ending.exit)),
                planned: false,
                unpublished: ending.unpublished.as_ref().map(|_| number),
            });
            while let Some(Output::Publish { incarnation }) = output {
                output = core.step(Event::Published {
                    incarnation,
                    accepted: true,
                });
            }
            let Some(Output::Wake { at_us }) = output else {
                panic!("{refused:?}: the end of start {start} is answered {output:?}");
            };
            waits.push((at_us - now_us) / SECOND);
            now_us = at_us;
        }
        assert_eq!(waits, [1, 2, 4, 8, 8, 8], "{refused:?}: the backoffs");
    }
}
