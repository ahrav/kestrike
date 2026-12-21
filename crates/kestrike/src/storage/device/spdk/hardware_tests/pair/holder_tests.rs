//! The holder's run over the scripted native layer: each line's form, the gate's refusals, and what each kind of
//! end counts.
//!
//! The scripted layer completes every queued command at the next completion poll, models a medium for the lanes'
//! reads and writes, and answers each Report with the bytes the case scripts. A scripted console's clock steps a
//! fixed time at each reading, so a run makes the same polls, the same ends and the same lines every time, and a
//! case holds whole lines. A case changes the script mid-run from the clock, at a reading it names.

use std::time::Duration;

use super::super::super::attach_tests::CONFIG;
use super::super::super::connect_tests::{bound, reservation_calls};
use super::super::super::disk::attached;
use super::super::super::disk_tests::{Call, SCRIPT, Scripted, calls};
use super::holder::{LANES, SPAN, Summary, hold, report_fields};
use super::station::{Station, limits, scripted};
use crate::bind::authority_tests::Placement;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::restart::LocalSource;
use crate::native::{Environment, registration_tests};
use crate::storage::ControllerEvent;
use crate::storage::gate_fixture::{arena, encode_report, foreign};

/// What one scripted run said and counted.
struct Ran {
    lines: Vec<String>,
    summary: Summary,
    own: Pair,
}

impl Ran {
    /// The lines that open with `prefix`.
    fn opening(&self, prefix: &str) -> Vec<&str> {
        (self.lines.iter())
            .filter(|line| line.starts_with(prefix))
            .map(String::as_str)
            .collect()
    }
}

/// Runs the holder for `seconds` over a scripted controller bound at `bdf`. `ahead` changes the script behind the
/// binding and ahead of the run, and `at` runs at each reading of the clock with the reading's number.
fn ran(bdf: &str, seconds: u64, ahead: impl FnOnce(Pair), at: impl FnMut(u32)) -> Ran {
    let setup = bound(bdf);
    let own = setup.lock.local().unwrap().pair();
    ahead(own);
    let (env, arena) = (Environment::detached(), arena());
    let station = Station {
        host: setup.host(),
        lock: &setup.lock,
        arena: &arena,
        registration: registration_tests::registered(&env, &arena),
        config: CONFIG,
        limits: limits(),
    };
    let bound = Duration::from_secs(seconds);
    let (lines, summary) = scripted(at, |console| {
        hold::<Scripted>(station, &Placement, bound, console)
    });
    assert!(!attached().contains(bdf), "the run ends detached");
    Ran {
        lines,
        summary,
        own,
    }
}

/// The Report bytes that show `own` on controller 1 and the other host's pair on controller 2, of which
/// `holder` holds the type-2 reservation, under `generation`.
fn two_rows(own: Pair, holder: Pair, generation: u32) -> Vec<u8> {
    let rows = [(1, own), (2, foreign())].map(|(cntlid, pair)| Registrant {
        cntlid,
        holder: pair == holder,
        pair,
    });
    let mut bytes = encode_report(2, &rows);
    bytes[..4].copy_from_slice(&generation.to_le_bytes());
    bytes
}

/// The status word of a generic status code.
fn generic(code: u16) -> u16 {
    code << 1
}

/// EVERY-END-PRINTS: a run of one second says exactly these lines. The start carries the wall clock and every
/// later line the milliseconds since it; each command ends on a line of its own with its raw status; the second's
/// lines give the ends and the longest interval between two of them, then what the driver recorded; and each
/// Report's line gives the generation, the type, the counts and each row from the Report's bytes.
#[test]
fn a_scripted_holder_says_every_line_in_its_form() {
    let ran = ran(
        "0000:d1:01.0",
        1,
        |_| {
            SCRIPT.with_borrow_mut(|script| {
                script.report_bytes[..4].copy_from_slice(&7u32.to_le_bytes());
                script.report_bytes[9] = 1;
                script.controller.as_mut().unwrap().cntlid = 0x21;
            });
        },
        |_| {},
    );
    let row =
        "| controller 0x0001 holds 1 host 09090909090909090909090909090909 key 0x0000000100000001";
    let report = format!(
        "check passed generation 7 type 2 registrants 1 persist 1 rows 1 own-holds 1 {row}"
    );
    let end = |n: u32, at: u32, op: &str, block: &str| {
        format!("holder end: n {n} at-ms {at} op {op} block {block} status 0x0000 end success")
    };
    let expected = [
        "holder start: unix-ms 1700000000000 seconds 1 lanes 2 span 16384".to_owned(),
        "holder identity: at-ms 100 instance i-0123456789abcdef0 boot 6f2a9a1c-0000-4000-8000-000000000001 \
         volume vol-0123456789abcdef0 address 0000:d1:01.0 serial vol0123456789abcdef0 controller 0x0021 host \
         09090909090909090909090909090909 key 0x0000000100000001"
            .to_owned(),
        end(1, 300, "register", "-"),
        end(2, 500, "acquire", "-"),
        end(3, 700, "report", "-"),
        format!("holder gate-report: n 0 at-ms 800 {report}"),
        end(4, 1100, "write", "0"),
        end(5, 1100, "write", "1"),
        end(6, 1300, "read", "0"),
        end(7, 1300, "read", "1"),
        end(8, 1500, "write", "0"),
        end(9, 1500, "write", "1"),
        end(10, 1700, "read", "0"),
        end(11, 1700, "read", "1"),
        end(12, 1900, "write", "0"),
        end(13, 1900, "write", "1"),
        "holder second: n 1 at-ms 2000 ended 13 gap-us 300000 in-flight 2".to_owned(),
        "holder driver: n 1 at-ms 2000 event none timeouts 0 last none gone 0".to_owned(),
        end(14, 2100, "read", "0"),
        end(15, 2100, "read", "1"),
        end(16, 2100, "report", "-"),
        format!("holder report: n 1 at-ms 2100 {report}"),
        end(17, 2300, "report", "-"),
        format!("holder last-report: n 2 at-ms 2400 {report}"),
        "holder summary: at-ms 2700 ends 17 errors 0 mismatches 0 reports 3 unheld 0 event none timeouts 0 gone 0"
            .to_owned(),
        "holder stop: at-ms 2800 proven 1 cc 0x00000000 csts 0x00000000".to_owned(),
        "holder detached: at-ms 2900".to_owned(),
        "holder left: the pair's registration and reservation stand as the last Report shows them, and the first \
         32768 bytes of the volume hold the lanes' patterns"
            .to_owned(),
    ];
    assert_eq!(ran.lines, expected);
    assert_eq!(ran.summary.judged(), Ok(()));
    assert_eq!(
        ran.own.exhid.bytes(),
        [9; 16],
        "the rows above are the state directory's pair"
    );
    assert_eq!(
        (LANES, SPAN),
        (2, 16384),
        "the start line and the left line state the lanes"
    );
}

/// ONE-QUEUE-PAIR: the run connects once and allocates one queue pair, every command of the run names that
/// pair, and the pair is freed once, behind the last command.
#[test]
fn the_holder_keeps_one_queue_pair_from_its_attach_to_its_stop() {
    let ran = ran("0000:d1:02.0", 1, |_| {}, |_| {});
    assert_eq!(ran.summary.judged(), Ok(()));
    let calls = calls();
    let count = |call| calls.iter().filter(|logged| **logged == call).count();
    assert_eq!(
        (
            count(Call::Connect),
            count(Call::AllocQpair),
            count(Call::Free)
        ),
        (1, 1, 1)
    );
    let last_submit = calls.iter().rposition(|call| *call == Call::Submit);
    let freed = calls.iter().position(|call| *call == Call::Free);
    assert!(
        last_submit < freed,
        "the pair is freed behind the last command"
    );
    SCRIPT.with_borrow(|script| {
        let pair = script.submits[0].qpair;
        assert!(script.submits.iter().all(|submit| submit.qpair == pair));
        assert_eq!(script.submits.len() as u64, ran.summary.ends);
    });
    let reservations = reservation_calls();
    assert_eq!(
        reservations[..3],
        [(Call::Register, 0), (Call::Acquire, 0), (Call::Report, 0)]
    );
    assert!(
        reservations[3..]
            .iter()
            .all(|call| *call == (Call::Report, 0))
    );
    assert_eq!(reservations.len() as u64, 2 + ran.summary.reports);
}

/// GATE-BEFORE-MEDIUM: a Register that ends in a reservation conflict ends the gate with no Acquire, no Report
/// and no read or write, and the run still stops and detaches before it reports the refusal.
#[test]
fn a_register_that_ends_in_a_conflict_refuses_the_gate_ahead_of_every_medium_command() {
    let ran = ran(
        "0000:d1:03.0",
        1,
        |_| SCRIPT.with_borrow_mut(|script| script.status.push_back(generic(0x83))),
        |_| {},
    );
    assert_eq!(
        ran.opening("holder end:"),
        ["holder end: n 1 at-ms 300 op register block - status 0x0106 end conflict"]
    );
    assert_eq!(
        ran.opening("holder gate:"),
        ["holder gate: at-ms 400 refused: the register ended in conflict, status 0x0106"]
    );
    assert_eq!(reservation_calls(), [(Call::Register, 0)]);
    SCRIPT.with_borrow(|script| {
        assert!(script.media.is_empty(), "no write reached the medium");
        assert_eq!(script.submits.len(), 1, "the Register alone was submitted");
    });
    assert_eq!(
        ran.summary.judged(),
        Err("the holder's gate refused: the register ended in conflict, status 0x0106".to_owned())
    );
    assert_eq!(
        ran.lines.last().map(String::as_str),
        Some(
            "holder left: the pair's registration and reservation stand as the last Report shows them, and the \
             run wrote nothing to the medium"
        )
    );
    assert_eq!(ran.opening("holder stop:").len(), 1);
    assert_eq!(ran.opening("holder detached:").len(), 1);
}

/// GATE-BEFORE-MEDIUM: a Report behind the Acquire that shows another pair holding ends the gate with no read or
/// write, and the Report's line prints both rows.
#[test]
fn a_gate_report_that_shows_another_holder_refuses_the_gate_ahead_of_every_medium_command() {
    let ran = ran(
        "0000:d1:04.0",
        1,
        |own| SCRIPT.with_borrow_mut(|script| script.report_bytes = two_rows(own, foreign(), 3)),
        |_| {},
    );
    let reports = ran.opening("holder gate-report:");
    assert_eq!(reports.len(), 1);
    assert!(
        reports[0].contains(" generation 3 type 2 registrants 2 persist 0 rows 2 own-holds 0 | controller 0x0001 holds 0 host ")
            && reports[0].contains(" | controller 0x0002 holds 1 host 02020202020202020202020202020202 key 0x"),
        "{reports:?}"
    );
    assert_eq!(
        ran.summary.refused.as_deref(),
        Some("the Report behind the Acquire does not show the own pair as the one holder")
    );
    SCRIPT.with_borrow(|script| {
        assert!(script.media.is_empty(), "no write reached the medium");
        assert_eq!(script.submits.len(), 3, "the gate's three commands alone");
    });
    assert_eq!((ran.summary.reports, ran.summary.unheld), (1, 1));
}

/// The other host's pair registers while the holder serves. The Reports behind it print the new
/// row with the holder's own row unchanged, and the run's judgement stands, since the other pair holds nothing.
#[test]
fn a_registration_made_mid_run_prints_in_the_next_report_and_leaves_the_holder_s_row_as_it_was() {
    let own = std::cell::Cell::new(None);
    let ran = ran(
        "0000:d1:05.0",
        2,
        |pair| own.set(Some(pair)),
        |reading| {
            if reading == 15 {
                let own = own.get().expect("the run starts behind the binding");
                SCRIPT.with_borrow_mut(|script| script.report_bytes = two_rows(own, own, 1));
            }
        },
    );
    assert_eq!(ran.summary.judged(), Ok(()));
    let rows = |line: &str| {
        line.split(" | ")
            .skip(1)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let reports = ran.opening("holder report:");
    let last = ran.opening("holder last-report:");
    let gate = ran.opening("holder gate-report:");
    assert_eq!((gate.len(), reports.len(), last.len()), (1, 2, 1));
    let own_row = rows(gate[0]);
    assert_eq!(own_row.len(), 1);
    for line in reports.iter().chain(&last) {
        assert!(
            line.contains(" generation 1 type 2 registrants 2 persist 0 rows 2 own-holds 1 | "),
            "{line}"
        );
        let both = rows(line);
        assert_eq!(both[0], own_row[0], "the holder's row is unchanged");
        assert!(
            both[1].starts_with(
                "controller 0x0002 holds 0 host 02020202020202020202020202020202 key 0x"
            )
        );
    }
    assert_eq!((ran.summary.reports, ran.summary.unheld), (4, 0));
}

/// EVERY-END-PRINTS: a write that ends in a reservation conflict prints its status under `conflict`, the lane
/// goes on with its next round, and the run's judgement fails on the one error.
#[test]
fn a_write_that_ends_in_a_conflict_prints_its_status_and_fails_the_judgement() {
    let ran = ran(
        "0000:d1:06.0",
        1,
        |_| {},
        |reading| {
            if reading == 14 {
                SCRIPT.with_borrow_mut(|script| script.status.push_back(generic(0x83)));
            }
        },
    );
    let conflicts: Vec<_> = (ran.lines.iter())
        .filter(|line| line.ends_with(" status 0x0106 end conflict"))
        .collect();
    assert_eq!(conflicts.len(), 1, "{:?}", ran.lines);
    assert!(conflicts[0].contains(" op write block 0 "), "{conflicts:?}");
    assert_eq!((ran.summary.errors, ran.summary.mismatches), (1, 0));
    assert!(!ran.summary.gone && ran.summary.event.is_none());
    let judged = ran.summary.judged().unwrap_err();
    assert!(
        judged.starts_with("the holder's run: ends ") && judged.contains(" errors 1 "),
        "{judged}"
    );
}

/// CHECKED-IO: a read whose bytes are not the pattern its lane wrote ends as a mismatch under a success status,
/// for that lane alone.
#[test]
fn a_read_that_differs_from_its_lane_s_write_ends_as_a_mismatch() {
    let ran = ran(
        "0000:d1:07.0",
        1,
        |_| {},
        |_| {
            // The first sector of lane 0's block reads as zeros whenever the clock is read, which is between a
            // write's submit and the submit of the read behind it.
            SCRIPT.with_borrow_mut(|script| {
                if let Some(sector) = script.media.get_mut(&0) {
                    sector.fill(0);
                }
            });
        },
    );
    let reads = ran.opening("holder end:");
    let ended = |block: usize, word: &str| {
        let tail = format!(" op read block {block} status 0x0000 end {word}");
        reads.iter().filter(|line| line.ends_with(&tail)).count()
    };
    assert!(
        ended(0, "mismatch") > 0 && ended(0, "success") == 0,
        "{reads:?}"
    );
    assert!(
        ended(1, "success") > 0 && ended(1, "mismatch") == 0,
        "{reads:?}"
    );
    assert_eq!(ran.summary.mismatches as usize, ended(0, "mismatch"));
    assert_eq!(ran.summary.errors, 0);
    assert!(ran.summary.judged().is_err());
}

/// A command that ends in Command Abort Requested is a controller event: the driver turns gone, the lanes' next
/// submits are refused and printed, the last Report is unread, and the summary carries the event.
#[test]
fn an_abort_status_turns_the_driver_gone_and_the_summary_carries_the_event() {
    let ran = ran(
        "0000:d1:08.0",
        1,
        |_| {},
        |reading| {
            if reading == 12 {
                SCRIPT.with_borrow_mut(|script| script.status.push_back(generic(0x07)));
            }
        },
    );
    let tail: Vec<&str> = ran.lines[8..].iter().map(String::as_str).collect();
    assert_eq!(
        tail,
        [
            "holder end: n 6 at-ms 1300 op read block 0 status 0x000e end abort",
            "holder refused: at-ms 1300 op write block 0 refusal DeviceLost",
            "holder end: n 7 at-ms 1300 op read block 1 status 0x0000 end success",
            "holder refused: at-ms 1300 op write block 1 refusal DeviceLost",
            "holder last-report: n 1 at-ms 1400 unread: the table refused the report: DeviceLost",
            "holder summary: at-ms 1700 ends 7 errors 3 mismatches 0 reports 2 unheld 1 event Abort timeouts 0 gone 1",
            "holder stop: at-ms 1800 proven 1 cc 0x00000000 csts 0x00000000",
            "holder detached: at-ms 1900",
            "holder left: the pair's registration and reservation stand as the last Report shows them, and the \
             first 32768 bytes of the volume hold the lanes' patterns",
        ]
    );
    assert_eq!(ran.summary.event, Some(ControllerEvent::Abort));
    assert!(ran.summary.gone);
    assert_eq!(
        ran.summary.judged(),
        Err(
            "the holder's run: ends 7 errors 3 mismatches 0 reports 2 unheld 1 event Abort timeouts 0 gone 1"
                .to_owned()
        )
    );
}

/// A Report's line prints the header and every row from the bytes, a row of any registrant included, and says
/// the own pair holds only where the Report shows it as the one holder.
#[test]
fn a_report_s_fields_come_from_its_bytes_and_the_own_pair_holds_only_as_the_one_holder() {
    let own = crate::storage::gate_fixture::own();
    let row = |cntlid, holder, pair| Registrant {
        cntlid,
        holder,
        pair,
    };
    let held = |bytes: &[u8]| report_fields(bytes, own);
    let alone = encode_report(2, &[row(0x21, true, own)]);
    assert_eq!(
        held(&alone),
        (
            "generation 0 type 2 registrants 1 persist 0 rows 1 own-holds 1 | controller 0x0021 holds 1 host \
             01010101010101010101010101010101 key 0x0000000100000001"
                .to_owned(),
            true
        )
    );
    let beside = encode_report(2, &[row(1, true, own), row(2, false, foreign())]);
    assert!(
        held(&beside).1,
        "a registrant that holds nothing leaves the own pair the one holder"
    );
    let unheld = |bytes: &[u8], why: &str| {
        let (fields, holds) = held(bytes);
        assert!(!holds && fields.contains(" own-holds 0"), "{why}: {fields}");
    };
    unheld(
        &encode_report(2, &[row(1, false, own)]),
        "the own row holds nothing",
    );
    unheld(
        &encode_report(0, &[row(1, true, own)]),
        "no type-2 reservation",
    );
    unheld(
        &encode_report(2, &[row(1, true, own), row(2, true, foreign())]),
        "another pair holds beside it",
    );
    unheld(&encode_report(2, &[row(2, true, foreign())]), "no own row");
    unheld(
        &encode_report(2, &[row(1, true, own), row(3, false, own)]),
        "two rows carry the own host identifier",
    );
    let rekeyed = Pair {
        key: foreign().key,
        ..own
    };
    unheld(
        &encode_report(2, &[row(1, true, rekeyed)]),
        "the own host identifier under another key",
    );
    let mut counted = alone.clone();
    counted[5] = 2;
    let (fields, holds) = held(&counted);
    assert!(
        !holds
            && fields
                .starts_with("generation 0 type 2 registrants 2 persist 0 rows 1 own-holds 0 | ")
    );
    // A row no identity codec admits, a zero host identifier under a zero key, prints as the controller wrote it.
    let mut raw = encode_report(2, &[row(1, true, own), row(2, false, foreign())]);
    raw[128 + 8..128 + 32].fill(0);
    assert!(held(&raw).0.ends_with(
        " | controller 0x0002 holds 0 host 00000000000000000000000000000000 key 0x0000000000000000"
    ));
    assert_eq!(
        held(&alone[..63]),
        ("unread: shorter than its header".to_owned(), false)
    );
}
