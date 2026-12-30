//! The planned exits of one owner of a whole volume, held to the list of requests, records and device commands that
//! `planned_exits_of_a_whole_volume.txt` keeps. The list was printed by the owner of an unsplit volume in a build whose
//! owners give each other no word.

use std::fmt::Write as _;

use super::super::Open;
use super::super::step_tests::{NEVER, STEP_US, step_duties_on, tick_fills};
use super::super::{capture_tests, roll_tests};
use super::{Built, Request, key, restart_request, transfer_request, warm};
use crate::host::Exit;
use crate::storage::CommandToken;
use crate::storage::device::sim::Stage as Step;
use crate::storage::gate_fixture::Control;
use crate::storage::store::sim::{Recorder, Request as Sent};
use crate::storage::store::{Key, Write};

const LIST: &str = include_str!("planned_exits_of_a_whole_volume.txt");

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// The requests and the commands in the order in which the store and the device took them, one a line, with a line that
/// repeats counted.
#[derive(Default)]
struct Listed {
    lines: Vec<(String, u32)>,
    tokens: Vec<CommandToken>,
    reservations: usize,
}

impl Listed {
    fn push(&mut self, line: String) {
        match self.lines.last_mut() {
            Some((last, count)) if *last == line => *count += 1,
            _ => self.lines.push((line, 1)),
        }
    }

    fn sent(&mut self, requests: Vec<Sent>) {
        let key = |key: &Key| match key {
            Key::Shard(shard) => format!("shard {}", shard.get()),
            Key::Page(shard, page) => format!("page {page} of {}", shard.get()),
            Key::Volume(_) => "volume".to_owned(),
            Key::Replacement(shard) => format!("replacement {}", shard.get()),
            Key::Standbys(_) => "standbys".to_owned(),
        };
        for request in requests {
            self.push(match request {
                Sent::Read(of) => format!("read {}", key(&of)),
                Sent::Write(of, Write::Create(value)) => {
                    format!("create {} {}", key(&of), hex(&value))
                }
                Sent::Write(of, Write::Exact { value, .. }) => {
                    format!("write {} {}", key(&of), hex(&value))
                }
                Sent::Device(name) => name.to_owned(),
            });
        }
    }

    fn commanded(&mut self, device: &crate::storage::device::sim::SimControl, registry: &Control) {
        let log = &registry.borrow().log;
        for command in &log[self.reservations..] {
            self.push(format!("reservation {command:?}"));
        }
        self.reservations = log.len();
        let ready = device.ready(Step::Execute);
        for (token, candidate) in ready.into_iter().zip(device.candidates(Step::Execute)) {
            if self.tokens.contains(&token) {
                continue;
            }
            self.tokens.push(token);
            let [.., operation, long, short, high, mid, low] = candidate.0;
            let sectors = u16::from_be_bytes([long, short]);
            let unit = u32::from_be_bytes([0, high, mid, low]);
            let name = ["read", "write"][usize::from(operation)];
            self.push(format!("device {name} {unit} for {sectors}"));
        }
    }
}

fn listed(name: &str, request: Option<Request>, exit: Exit) -> String {
    let built = Built::BOTH;
    assert!(built.capturing && built.rolling);
    roll_tests::reset();
    let mut list = Listed::default();
    let ended = crate::host::serve::loop_tests::staged_over_on(
        warm(),
        super::own_alone(),
        || crate::storage::warm_sim::storage(1),
        |mut stage| {
            let recorder = Recorder::new(&stage.store);
            let policy = capture_tests::policy_every(NEVER);
            let mut duties = step_duties_on(&stage, recorder.clone(), Some(policy), STEP_US)
                .rolling(roll_tests::deadline(), 0)
                .requesting(key(), roll_tests::deadline());
            let (storage, device) = (stage.storage, stage.rounds.control.clone());
            let registry = stage.registry.clone();
            list.reservations = registry.borrow().log.len();
            let mut asked = false;
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    tick_fills(storage, now);
                    if duties.open == Open::Opened && !asked {
                        asked = true;
                        list.push("asked".to_owned());
                        match (request, duties.read.as_ref()) {
                            (Some(request), Some(read)) => {
                                duties.deliver(&request(read.value()));
                            }
                            _ => duties.roll_due = true,
                        }
                    }
                    let exit = duties.turn(owner, now);
                    list.sent(recorder.take());
                    list.commanded(&device, &registry);
                    exit
                },
            );
            list.sent(recorder.take());
            list.commanded(&device, &registry);
            served.exit
        },
    );
    assert_eq!(ended, exit, "{name}");
    let mut lines = format!("{name}\n");
    for (line, count) in list.lines {
        let _ = match count {
            1 => writeln!(lines, "  {line}"),
            count => writeln!(lines, "  {line} x {count}"),
        };
    }
    lines
}

fn exits() -> String {
    let planned = Exit::Rerun(crate::host::Rerun::Planned);
    [
        listed("transfer", Some(transfer_request), Exit::Stopped),
        listed("restart", Some(restart_request), planned.clone()),
        listed("roll", None, planned),
    ]
    .concat()
}

/// One owner of a whole volume sends the requests, writes the records and issues the device commands of the list, byte
/// for byte and in its order, through a transfer, a restart and a roll.
#[test]
fn the_planned_exits_of_a_whole_volume_keep_their_requests_records_and_device_commands() {
    let ran = exits();
    let line = ran
        .lines()
        .zip(LIST.lines())
        .position(|(ran, kept)| ran != kept);
    assert_eq!(line, None, "the first line that differs, of {ran}");
    assert_eq!(ran.lines().count(), LIST.lines().count());
}
