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
use super::super::super::disk_tests::{Call, SCRIPT, Script, Scripted, calls, facts};
use super::super::super::limits::NamespaceFacts;
use super::holder::{LANES, SPAN, Summary, hold, report_fields};
use super::station::{Console, STEP, Station, UNIX_MS, limits, scripted};
use crate::bind::authority_tests::{Placement, Setup};
use crate::bind::{DEVICE_LOCKS, DeviceLock};
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::restart::LocalSource;
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::gate_fixture::{arena, encode_report, foreign};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, ControllerEvent};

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
    ran_over(bound(bdf), bdf, seconds, ahead, at)
}

/// [`ran`] over the binding `setup` of the controller at `bdf`, for a case that needs the binding's state
/// directory ahead of the run.
fn ran_over(
    setup: Setup,
    bdf: &str,
    seconds: u64,
    ahead: impl FnOnce(Pair),
    at: impl FnMut(u32),
) -> Ran {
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
        "holder second: n 1 at-ms 2000 ended 10 gap-us 200000 in-flight 2".to_owned(),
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
        "holder left: the pair's registration and reservation stand as the last Report shows them, and the run \
         submitted writes of the lanes' patterns to the first 32768 bytes of the volume"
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
        // The run overwrites the lanes' blocks and nothing else: the first 32 KiB, in sectors of 512 bytes.
        let sectors = u64::from(LANES as u32 * SPAN) / 512;
        assert!(
            (script.submits.iter()).all(|submit| submit.lba + u64::from(submit.count) <= sectors),
            "every read and write lies inside the lanes' blocks"
        );
        assert!(script.media.keys().all(|lba| *lba < sectors));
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
            "holder left: the run took no Report of the pair's registration and reservation, and the run wrote \
             nothing to the medium"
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
    let conflict = (ran.lines.iter())
        .position(|line| line == conflicts[0])
        .expect("the conflict's line");
    assert!(
        ran.lines[conflict..]
            .iter()
            .any(|line| line.ends_with(" op write block 0 status 0x0000 end success")),
        "the lane goes on with a write of its next round: {:?}",
        ran.lines
    );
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
             run submitted writes of the lanes' patterns to the first 32768 bytes of the volume",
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
        &encode_report(1, &[row(1, true, own)]),
        "a reservation of another type than Exclusive Access",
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

/// GATE-BEFORE-MEDIUM: a Report the driver's identity check refused opens no gate, whatever its rows show. The
/// Report here counts nine registrants where the run's limits bound eight, which the driver's check reads as
/// inconclusive, and its rows show the own pair as the one holder: the line prints the refusal and every row,
/// and no read or write follows.
#[test]
fn a_report_the_driver_s_check_refused_opens_no_gate_whatever_its_rows_show() {
    let ran = ran(
        "0000:d1:09.0",
        1,
        |own| {
            let rows: Vec<Registrant> = (1..=9)
                .map(|cntlid| Registrant {
                    cntlid,
                    holder: cntlid == 1,
                    pair: if cntlid == 1 { own } else { foreign() },
                })
                .collect();
            SCRIPT.with_borrow_mut(|script| script.report_bytes = encode_report(2, &rows));
        },
        |_| {},
    );
    let reports = ran.opening("holder gate-report:");
    assert_eq!(reports.len(), 1);
    assert!(
        reports[0].starts_with(
            "holder gate-report: n 0 at-ms 800 check Inconclusive { regctl: 9 } generation 0 type 2 registrants 9 \
             persist 0 rows 9 own-holds 1 | controller 0x0001 holds 1 host "
        ),
        "{reports:?}"
    );
    assert_eq!(reports[0].matches(" | controller ").count(), 9);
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

/// GATE-BEFORE-MEDIUM: a Report the driver's check passed opens no gate where the shared parser refuses its
/// bytes. The Report here shows the own pair as the one holder and, under the own key, a second host identifier
/// that holds nothing. The driver's check holds the rows of the own host identifier alone and passes it; the
/// parser refuses a key under two host identifiers. The line prints that refusal and both rows, and the run
/// submits no read or write.
#[test]
fn a_report_whose_key_stands_under_two_host_identifiers_opens_no_gate() {
    let ran = ran(
        "0000:d2:03.0",
        1,
        |own| {
            let beside = Pair {
                key: own.key,
                ..foreign()
            };
            let rows = [(1, own), (2, beside)].map(|(cntlid, pair)| Registrant {
                cntlid,
                holder: pair == own,
                pair,
            });
            SCRIPT.with_borrow_mut(|script| script.report_bytes = encode_report(2, &rows));
        },
        |_| {},
    );
    let reports = ran.opening("holder gate-report:");
    assert_eq!(reports.len(), 1);
    assert!(
        reports[0].starts_with(
            "holder gate-report: n 0 at-ms 800 check DuplicateKey generation 0 type 2 registrants 2 persist 0 rows 2 \
             own-holds 1 | controller 0x0001 holds 1 host 09090909090909090909090909090909 key 0x0000000100000001 | \
             controller 0x0002 holds 0 host 02020202020202020202020202020202 key 0x0000000100000001"
        ),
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

/// CHECKED-IO: a write that ends behind the run's bound is still read back. The conflict at reading 14 restarts
/// lane 0's round with a write, so that lane's writes end where the other's reads do and its last write ends
/// behind the bound; each write that ended in success still has its read, which matched.
#[test]
fn a_write_that_ends_behind_the_bound_is_still_read_back() {
    let ran = ran(
        "0000:d1:0a.0",
        1,
        |_| {},
        |reading| {
            if reading == 14 {
                SCRIPT.with_borrow_mut(|script| script.status.push_back(generic(0x83)));
            }
        },
    );
    let second = (ran.lines.iter())
        .position(|line| line.starts_with("holder second: n 1 "))
        .expect("the bound's second prints");
    assert!(
        ran.lines[second..]
            .iter()
            .any(|line| line.ends_with(" op write block 0 status 0x0000 end success")),
        "premise: a write of block 0 ended behind the bound: {:?}",
        ran.lines
    );
    let ends = ran.opening("holder end:");
    for block in 0..LANES {
        let ended = |op: &str| {
            let tail = format!(" op {op} block {block} status 0x0000 end success");
            ends.iter().filter(|line| line.ends_with(&tail)).count()
        };
        assert_eq!(
            ended("write"),
            ended("read"),
            "block {block}: each write that ended in success was read back: {ends:?}"
        );
    }
    assert_eq!((ran.summary.errors, ran.summary.mismatches), (1, 0));
}

/// EVERY-END-PRINTS: a reservation command whose wait ended ahead of its terminal still ends under its own
/// word. The device finishes nothing for the Register's whole wait, so the gate refuses; the stop's polls then
/// deliver the Register's end, which prints as a Register's and not as a Report's.
#[test]
fn a_register_that_ends_behind_its_wait_prints_under_its_own_word() {
    let ran = ran(
        "0000:d1:0b.0",
        1,
        |_| SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 400])),
        |reading| {
            if reading == 110 {
                SCRIPT.with_borrow_mut(|script| script.finished.clear());
            }
        },
    );
    assert_eq!(
        ran.opening("holder gate:"),
        ["holder gate: at-ms 10500 refused: the register did not end"]
    );
    let ends = ran.opening("holder end:");
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert!(
        ends[0].starts_with("holder end: n 1 at-ms ") && ends[0].contains(" op register block - "),
        "{ends:?}"
    );
    assert!(ran.summary.judged().is_err());
}

/// GATE-BEFORE-MEDIUM: an Acquire that ends in a reservation conflict ends the gate behind the Register, with no
/// Report and no read or write.
#[test]
fn an_acquire_that_ends_in_a_conflict_refuses_the_gate_ahead_of_every_medium_command() {
    let ran = ran(
        "0000:d1:0c.0",
        1,
        |_| SCRIPT.with_borrow_mut(|script| script.status.extend([0, generic(0x83)])),
        |_| {},
    );
    assert_eq!(
        ran.opening("holder gate:"),
        ["holder gate: at-ms 600 refused: the acquire ended in conflict, status 0x0106"]
    );
    assert_eq!(
        reservation_calls(),
        [(Call::Register, 0), (Call::Acquire, 0)]
    );
    SCRIPT.with_borrow(|script| {
        assert!(script.media.is_empty(), "no write reached the medium");
        assert_eq!(
            script.submits.len(),
            2,
            "the Register and the Acquire alone"
        );
    });
    assert!(ran.summary.judged().is_err());
}

/// A second whose Report is not sent, because the one before is still in flight, shows no holder: its line says
/// so, and the run's judgement fails on it. The device finishes nothing from the first second's Report to behind
/// the second second's line.
#[test]
fn a_second_that_takes_no_report_fails_the_judgement() {
    let ran = ran(
        "0000:d1:0d.0",
        2,
        |_| {},
        |reading| {
            SCRIPT.with_borrow_mut(|script| match reading {
                20 => script.finished.extend([0; 50]),
                31 => script.finished.clear(),
                _ => {}
            });
        },
    );
    assert_eq!(
        ran.opening("holder report: n 2 "),
        ["holder report: n 2 at-ms 3000 unsent: report 1 is in flight"]
    );
    assert_eq!(
        (ran.summary.errors, ran.summary.mismatches),
        (0, 0),
        "every command ended in success"
    );
    assert_eq!(ran.summary.unheld, 1, "the second that took no Report");
    let judged = ran.summary.judged().unwrap_err();
    assert!(judged.contains(" unheld 1 "), "{judged}");
}

/// A second whose Report the table refuses to submit prints the refusal as a Report that was not sent and counts
/// an error, on which the judgement fails; the lanes go on and the run takes its last Report. The driver's
/// request pool is exhausted for the one submit behind the clock's reading of the first second, which is that
/// second's Report.
#[test]
fn a_second_whose_report_the_table_refuses_prints_the_refusal_and_fails_the_judgement() {
    let ran = ran(
        "0000:d2:06.0",
        1,
        |_| {},
        |reading| {
            if reading == 20 {
                SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
            }
        },
    );
    assert_eq!(
        ran.opening("holder report: n 1 "),
        [
            "holder report: n 1 at-ms 2000 unsent: Device(SubmitRefusal { reason: QueueFull, code: Some(12) })"
        ]
    );
    assert_eq!(
        reservation_calls().len(),
        5,
        "the gate's three commands, the refused Report and the last one"
    );
    assert_eq!(ran.opening("holder last-report: n 2 ").len(), 1);
    assert_eq!((ran.summary.errors, ran.summary.mismatches), (1, 0));
    let judged = ran.summary.judged().unwrap_err();
    assert!(judged.contains(" errors 1 "), "{judged}");
}

/// Runs the holder for `seconds` over a scripted controller bound at `bdf`, under a clock that steps as a
/// scripted console's does and from reading `from` on shows `lost` more: the run did not run across that time.
/// Returns the lines it said and its summary.
fn ran_across(bdf: &str, seconds: u64, (from, lost): (u32, Duration)) -> (Vec<String>, Summary) {
    let setup = bound(bdf);
    let (env, arena) = (Environment::detached(), arena());
    let station = Station {
        host: setup.host(),
        lock: &setup.lock,
        arena: &arena,
        registration: registration_tests::registered(&env, &arena),
        config: CONFIG,
        limits: limits(),
    };
    let (mut lines, mut readings) = (Vec::new(), 0);
    let mut clock = || {
        readings += 1;
        STEP * readings
            + if readings < from {
                Duration::ZERO
            } else {
                lost
            }
    };
    let mut say = |line: String| lines.push(line);
    let mut console = Console {
        unix_ms: UNIX_MS,
        clock: &mut clock,
        say: &mut say,
    };
    let bound = Duration::from_secs(seconds);
    let summary = hold::<Scripted>(station, &Placement, bound, &mut console);
    assert!(!attached().contains(bdf), "the run ends detached");
    (lines, summary)
}

/// The lines of `lines` that open with `prefix`.
fn opening<'l>(lines: &'l [String], prefix: &str) -> Vec<&'l str> {
    (lines.iter())
        .filter(|line| line.starts_with(prefix))
        .map(String::as_str)
        .collect()
}

/// A second that passed with no reading of the run's clock is unsent and fails the judgement, and no Report
/// submitted later carries its number. The clock here steps as a scripted console's does through the first
/// second's lines and from reading 22 on shows three seconds more: the run did not run across them, and its next
/// reading stands behind its bound of three seconds. Second 2 passed with no sample, and the sample taken at
/// that reading is second 3's.
#[test]
fn a_second_that_passed_with_no_reading_of_the_clock_is_unsent_and_no_later_report_fills_it() {
    let (lines, summary) = ran_across("0000:d2:05.0", 3, (22, Duration::from_secs(3)));
    let opening = |prefix: &str| opening(&lines, prefix);
    assert_eq!(
        opening("holder second: n 1 ").len(),
        1,
        "premise: the first second's lines stand ahead of the jump: {lines:?}"
    );
    assert_eq!(
        opening("holder report: n 2 "),
        ["holder report: n 2 at-ms 5200 unsent: the second passed with no reading of the clock"]
    );
    assert!(opening("holder second: n 2 ").is_empty(), "{lines:?}");
    assert_eq!(
        opening("holder second: n 3 at-ms 5200 ").len(),
        1,
        "{lines:?}"
    );
    assert_eq!(
        (summary.errors, summary.mismatches, summary.unheld),
        (0, 0, 1),
        "every command ended in success, and one second took no Report"
    );
    let judged = summary.judged().unwrap_err();
    assert!(judged.contains(" unheld 1 "), "{judged}");
}

/// Seconds that passed with no reading of the clock inside the run's bound are unsent, no Report is submitted
/// under their numbers, and the run goes on to its later seconds and its last Report. The bound is six seconds
/// and the clock shows three seconds more from reading 22 on, so that reading stands in the run's fifth second:
/// seconds 2 and 3 passed with no sample, the sample taken there is second 4's, and seconds 5 and 6 follow at
/// their own times. The Reports the run submits are the gate's, those of seconds 1, 4, 5 and 6, and the last.
#[test]
fn seconds_missed_inside_the_bound_are_unsent_and_the_run_goes_on_to_its_later_seconds() {
    let (lines, summary) = ran_across("0000:d2:08.0", 6, (22, Duration::from_secs(3)));
    let opening = |prefix: &str| opening(&lines, prefix);
    let unsent = |n: u32| {
        format!(
            "holder report: n {n} at-ms 5200 unsent: the second passed with no reading of the clock"
        )
    };
    assert_eq!(opening("holder report: n 2 "), [unsent(2)]);
    assert_eq!(opening("holder report: n 3 "), [unsent(3)]);
    for missed in [2, 3] {
        let second = format!("holder second: n {missed} ");
        assert!(opening(&second).is_empty(), "{lines:?}");
    }
    assert_eq!(
        opening("holder second: n 4 at-ms 5200 ").len(),
        1,
        "{lines:?}"
    );
    for taken in [1, 4, 5, 6] {
        let (second, report) = (
            format!("holder second: n {taken} "),
            format!("holder report: n {taken} "),
        );
        assert_eq!(opening(&second).len(), 1, "second {taken}: {lines:?}");
        let reports = opening(&report);
        assert!(
            reports.len() == 1 && reports[0].contains(" check passed "),
            "second {taken}: {reports:?}"
        );
    }
    assert_eq!(opening("holder last-report: n 7 ").len(), 1, "{lines:?}");
    assert_eq!(
        reservation_calls().len(),
        8,
        "the Register, the Acquire and six Reports: none under a missed second's number"
    );
    assert_eq!(
        (summary.errors, summary.reports, summary.unheld),
        (0, 6, 2),
        "every command ended in success, and two seconds took no Report"
    );
    let judged = summary.judged().unwrap_err();
    assert!(judged.contains(" unheld 2 "), "{judged}");
}

/// The run's table stands at the depth the attach granted. A queue of eight entries accepts six commands where
/// the configuration asks for eight, and the run passes over it: a table at the configured depth is refused with
/// the controller attached. Such a queue completes two commands a poll, so the device finishes two at a time.
#[test]
fn a_queue_that_grants_fewer_commands_than_configured_still_carries_the_run() {
    assert_eq!(CONFIG.queue_depth, 8, "premise: the configured depth");
    let ran = ran(
        "0000:d1:0e.0",
        1,
        |_| {
            SCRIPT.with_borrow_mut(|script| {
                script.entries = Some(8);
                script.facts = Some(NamespaceFacts {
                    max_queue_size: 8,
                    ..facts()
                });
                script.finished.extend([2; 400]);
            });
        },
        |_| {},
    );
    assert_eq!(ran.summary.judged(), Ok(()));
    assert!(ran.opening("holder gate:").is_empty(), "{:?}", ran.lines);
}

/// The identity line is of the mappings the run read ahead of its attach, and no mappings file is read while the
/// controller is attached. Here the file is gone at the clock reading of the identity line: the line still names
/// the entry the attach admitted, and the run goes on to its stop and passes.
#[test]
fn the_identity_line_reads_no_mappings_file_behind_the_attach() {
    let bdf = "0000:d1:0f.0";
    let setup = bound(bdf);
    let file = setup.lock.state_dir().join("mappings");
    let ran = ran_over(
        setup,
        bdf,
        1,
        |_| {},
        |reading| {
            if reading == 1 {
                std::fs::remove_file(&file)
                    .expect("premise: the file stands until the identity line");
            }
        },
    );
    let identity = ran.opening("holder identity:");
    assert_eq!(identity.len(), 1, "{:?}", ran.lines);
    assert!(
        identity[0].contains(&format!(
            " volume vol-0123456789abcdef0 address {bdf} serial "
        )),
        "{identity:?}"
    );
    assert_eq!(ran.summary.judged(), Ok(()));
}

/// The judgement fails on each of its clauses alone: a Report that showed no holder, a controller event, a
/// timeout and a driver that turned gone, each over a run that is clean otherwise.
#[test]
fn each_clause_of_the_judgement_fails_a_run_that_is_clean_otherwise() {
    let clean = Summary {
        ends: 9,
        reports: 3,
        ..Summary::default()
    };
    assert_eq!(clean.judged(), Ok(()));
    for (word, failed) in [
        (
            " unheld 1 ",
            Summary {
                unheld: 1,
                ..clean.clone()
            },
        ),
        (
            " event Abort ",
            Summary {
                event: Some(ControllerEvent::Abort),
                ..clean.clone()
            },
        ),
        (
            " timeouts 1 ",
            Summary {
                timeouts: 1,
                ..clean.clone()
            },
        ),
        (
            " gone 1",
            Summary {
                gone: true,
                ..clean.clone()
            },
        ),
        (
            " errors 1 ",
            Summary {
                errors: 1,
                ..clean.clone()
            },
        ),
        (
            " mismatches 1 ",
            Summary {
                mismatches: 1,
                ..clean.clone()
            },
        ),
    ] {
        let judged = failed.judged().unwrap_err();
        assert!(
            judged.starts_with("the holder's run: ") && judged.contains(word),
            "{word}: {judged}"
        );
    }
}

/// A mid-run Report that shows the other pair holding fails the judgement on that alone: the lanes go on, every
/// command ends in success, and the Reports behind the change count as showing no hold.
#[test]
fn a_report_that_shows_the_hold_lost_mid_run_fails_a_run_whose_commands_all_succeed() {
    let own = std::cell::Cell::new(None);
    let ran = ran(
        "0000:d1:10.0",
        2,
        |pair| own.set(Some(pair)),
        |reading| {
            if reading == 15 {
                let own = own.get().expect("the run starts behind the binding");
                SCRIPT.with_borrow_mut(|script| script.report_bytes = two_rows(own, foreign(), 1));
            }
        },
    );
    assert_eq!((ran.summary.errors, ran.summary.mismatches), (0, 0));
    assert_eq!(
        (ran.summary.reports, ran.summary.unheld),
        (4, 3),
        "the gate's Report held; the two seconds' and the last one did not"
    );
    let judged = ran.summary.judged().unwrap_err();
    assert!(
        judged.contains(" errors 0 ") && judged.contains(" unheld 3 "),
        "{judged}"
    );
}

/// A Report behind an opened gate that the shared parser refuses shows no holder: its line prints the refusal,
/// it counts with the Reports that showed none, and the judgement fails though every command ended in success.
/// From reading 15 on, behind the gate, the controller's Reports show the own pair holding and, under the own
/// key, a second host identifier that holds nothing, which the driver's check passes.
#[test]
fn a_later_report_the_parser_refuses_shows_no_holder_and_fails_the_judgement() {
    let own = std::cell::Cell::new(None);
    let ran = ran(
        "0000:d2:09.0",
        2,
        |pair| own.set(Some(pair)),
        |reading| {
            if reading == 15 {
                let own = own.get().expect("the run starts behind the binding");
                let beside = Pair {
                    key: own.key,
                    ..foreign()
                };
                let rows = [(1, own), (2, beside)].map(|(cntlid, pair)| Registrant {
                    cntlid,
                    holder: pair == own,
                    pair,
                });
                SCRIPT.with_borrow_mut(|script| script.report_bytes = encode_report(2, &rows));
            }
        },
    );
    assert!(
        ran.opening("holder gate:").is_empty(),
        "premise: the gate opened on its own Report: {:?}",
        ran.lines
    );
    let refused =
        " check DuplicateKey generation 0 type 2 registrants 2 persist 0 rows 2 own-holds 1 | ";
    assert_eq!(
        ran.opening("holder report: n 1 at-ms 2100 check ").len(),
        1,
        "{:?}",
        ran.lines
    );
    let later = [
        "holder report: n 1 ",
        "holder report: n 2 ",
        "holder last-report: n 3 ",
    ];
    for word in later {
        let lines = ran.opening(word);
        assert!(
            lines.len() == 1 && lines[0].contains(refused),
            "{word}: {lines:?}"
        );
    }
    assert_eq!((ran.summary.errors, ran.summary.mismatches), (0, 0));
    assert_eq!(
        (ran.summary.reports, ran.summary.unheld),
        (4, 3),
        "the gate's Report held; the two seconds' and the last one did not"
    );
    let judged = ran.summary.judged().unwrap_err();
    assert!(
        judged.contains(" errors 0 ") && judged.contains(" unheld 3 "),
        "{judged}"
    );
}

/// A run whose commands stay in flight past the bound and their patience takes no last Report, which would run
/// ahead of their ends: it says so, and the stop then ends each command, which prints under `stopped` and fails
/// the judgement. The device finishes nothing from the first second's Report on.
#[test]
fn a_run_that_stalls_takes_no_last_report_and_its_stop_ends_what_is_in_flight() {
    let ran = ran(
        "0000:d2:01.0",
        1,
        |_| {},
        |reading| {
            if reading == 20 {
                SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 4000]));
            }
        },
    );
    let last = ran.opening("holder last-report:");
    assert_eq!(last.len(), 1, "{:?}", ran.lines);
    assert!(
        last[0].starts_with("holder last-report: n 2 at-ms ")
            && last[0].ends_with(" untaken: commands stayed in flight past the bound"),
        "{last:?}"
    );
    let untaken = (ran.lines.iter())
        .position(|line| line == last[0])
        .expect("the line's place");
    let stopped: Vec<&str> = ran.lines[untaken..]
        .iter()
        .filter(|line| line.ends_with(" status none end stopped"))
        .map(String::as_str)
        .collect();
    assert_eq!(
        stopped.len(),
        3,
        "two lanes' commands and the second's Report: {:?}",
        ran.lines
    );
    assert!(
        stopped
            .iter()
            .any(|line| line.contains(" op report block - "))
    );
    assert!(ran.summary.errors >= 3 && ran.summary.unheld >= 1);
    assert!(ran.summary.judged().is_err());
}

type Registering =
    for<'a> fn(&'a Environment, &'a BufferArena<TestPlatform>) -> ArenaRegistration<'a>;

fn ended(
    bdf: &'static str,
    timeout_admin_us: u64,
    registration: Registering,
    script: fn(&mut Script),
) -> Result<(String, bool), String> {
    relocked(bdf, timeout_admin_us, registration, script).0
}

type Relocked = Result<(), std::io::ErrorKind>;

fn relocked(
    bdf: &'static str,
    timeout_admin_us: u64,
    registration: Registering,
    script: fn(&mut Script),
) -> (Result<(String, bool), String>, Relocked) {
    let (rooted, root) = std::sync::mpsc::channel();
    let ended = parked(move || {
        let setup = bound(bdf);
        let locks = setup.host().under_root(std::path::Path::new(DEVICE_LOCKS));
        rooted
            .send(locks)
            .expect("the case reads the lock directory");
        SCRIPT.with_borrow_mut(script);
        let (env, arena) = (Environment::detached(), arena());
        let config = super::super::super::disk::SpdkConfig {
            timeout_admin_us,
            ..CONFIG
        };
        let station = Station {
            host: setup.host(),
            lock: &setup.lock,
            arena: &arena,
            registration: registration(&env, &arena),
            config,
            limits: limits(),
        };
        let bound = Duration::from_secs(1);
        scripted(
            |_| {},
            |console| hold::<Scripted>(station, &Placement, bound, console),
        );
    });
    let locks = root.recv().expect("the run bound its device");
    let relocked = (DeviceLock::acquire(&locks, bdf).map(drop)).map_err(|error| error.kind());
    (ended, relocked)
}

/// `parked` runs `run` on a separate thread and returns the reason for its first park, with whether a detach
/// preceded that park.
pub(super) fn parked(run: impl FnOnce() + Send + 'static) -> Result<(String, bool), String> {
    use std::sync::mpsc::RecvTimeoutError;
    let (holding, held) = std::sync::mpsc::channel();
    let ran = std::thread::spawn(move || {
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let detached = calls().contains(&Call::Detach);
            holding.send((why.to_owned(), detached)).unwrap();
        })));
        run();
    });
    let parked = held.recv_timeout(Duration::from_secs(30));
    parked.map_err(|error| match error {
        RecvTimeoutError::Timeout => "the run neither parked nor ended".to_owned(),
        RecvTimeoutError::Disconnected => match ran.join() {
            Ok(()) => "the run returned".to_owned(),
            Err(panic) => *panic.downcast::<String>().expect("a formatted panic"),
        },
    })
}

#[test]
fn a_holder_whose_attach_keeps_its_controller_parks_with_its_custody() {
    crate::storage::device::isolated(
        "storage::device::spdk::hardware_tests::pair::holder_tests::a_holder_whose_attach_keeps_its_controller_parks_with_its_custody",
        || {
            let capture = crate::storage::SpdkAttachError::Capture;
            let kept = format!(
                "attach: {capture}\nkestrike: the refused attach kept the controller attached"
            );
            let unproven: fn(&mut Script) = |script| {
                script.namespace_data = None;
                script.registers.extend([super::super::masks(); 4096]);
            };
            let undetached: fn(&mut Script) = |script| {
                script.namespace_data = None;
                script.detach.push_back(-libc::ENOMEM);
            };
            let released: fn(&mut Script) = |script| script.namespace_data = None;
            let unwound = "kestrike: the attach unwound with its controller's stop unproven";
            let configuring: fn(&mut Script) = |script| script.facts = None;
            let connecting: fn(&mut Script) = |script| {
                script.connecting = Some(Box::new(|| panic!("planted in the native connect")));
            };
            let admin = 30 * CONFIG.timeout_admin_us;
            let rows = [
                (
                    ("0000:d1:1f.3", 1, unproven),
                    Ok((format!("{kept} with its stop unproven"), false)),
                ),
                (
                    ("0000:d1:1f.4", admin, undetached),
                    Ok((format!("{kept} behind a refused detach"), true)),
                ),
                (
                    ("0000:d1:1f.5", admin, released),
                    Err(format!("the holder's attach refused: {capture}")),
                ),
                (
                    ("0000:d1:1e.0", admin, configuring),
                    Ok((
                        format!("attach: scripted namespace facts\n{unwound}"),
                        false,
                    )),
                ),
                (
                    ("0000:d1:1e.1", admin, connecting),
                    Ok((
                        format!("attach: planted in the native connect\n{unwound}"),
                        false,
                    )),
                ),
            ];
            for ((bdf, timeout_admin_us, script), expected) in rows {
                let parks = expected.is_ok();
                let (ended, relocked) = relocked(
                    bdf,
                    timeout_admin_us,
                    registration_tests::registered,
                    script,
                );
                assert_eq!(ended, expected, "{bdf}");
                assert_eq!(attached().contains(bdf), parks, "{bdf}");
                if parks {
                    assert_eq!(
                        relocked,
                        Err(std::io::ErrorKind::WouldBlock),
                        "{bdf}: a parked attach keeps its device lock"
                    );
                }
            }
        },
    );
}

#[test]
fn a_step_that_fails_behind_the_holder_s_attach_ends_its_driver_through_the_proven_stop() {
    crate::storage::device::isolated(
        "storage::device::spdk::hardware_tests::pair::holder_tests::a_step_that_fails_behind_the_holder_s_attach_ends_its_driver_through_the_proven_stop",
        || {
            const BDF: &str = "0000:d1:1f.6";
            let unverified = registration_tests::mistranslated;
            let Err(unwound) = ended(BDF, CONFIG.timeout_admin_us, unverified, |_| {}) else {
                panic!("the run parked behind a stop that the script proves");
            };
            assert!(
                !attached().contains(BDF),
                "the stop detached the controller"
            );
            assert!(
                unwound.starts_with("the holder's driver did not turn ready: Verify(")
                    && unwound.ends_with("; its stop: Ok(())"),
                "{unwound}"
            );
        },
    );
}

#[test]
fn a_holder_whose_table_stays_unquiesced_parks_with_its_custody() {
    crate::storage::device::isolated(
        "storage::device::spdk::hardware_tests::pair::holder_tests::a_holder_whose_table_stays_unquiesced_parks_with_its_custody",
        || {
            const BDF: &str = "0000:d1:1f.7";
            let registered = registration_tests::registered;
            let parked = ended(BDF, CONFIG.timeout_admin_us, registered, |script| {
                script.finished.extend([0; 4096]);
                script.registers.extend([super::super::masks(); 4096]);
            });
            let notice = "the holder's table stayed unquiesced: Draining { outstanding: 1 }";
            assert_eq!(parked, Ok((notice.to_owned(), false)));
            assert!(attached().contains(BDF));
        },
    );
}

pub(super) fn slow_stop_poll() {
    if calls().contains(&Call::Disconnect) {
        std::thread::sleep(super::super::PATIENCE);
    } else {
        Scripted::on_admin_poll(Box::new(slow_stop_poll));
    }
}

#[test]
fn a_holder_whose_stop_stays_unproven_behind_a_quiesced_table_parks_with_its_custody() {
    crate::storage::device::isolated(
        "storage::device::spdk::hardware_tests::pair::holder_tests::a_holder_whose_stop_stays_unproven_behind_a_quiesced_table_parks_with_its_custody",
        || {
            const BDF: &str = "0000:d2:0b.0";
            let registered = registration_tests::registered;
            let parked = ended(BDF, CONFIG.timeout_admin_us, registered, |script| {
                script.polling = Some(Box::new(slow_stop_poll));
                script.registers.extend([super::super::masks(); 4096]);
            });
            let notice = "the controller's stop stayed unproven";
            assert_eq!(parked, Ok((notice.to_owned(), false)));
            assert!(attached().contains(BDF));
        },
    );
}

#[test]
fn a_holder_over_an_entry_whose_kind_takes_no_reservation_refuses_ahead_of_the_native_connect() {
    use super::super::super::attach_tests::{Live, recorded_attach};
    let rows = [
        (1, "nvme on 1d0f:cd01", "0000:d2:0c.0"),
        (3, "hdd on 1d0f:8061", "0000:d2:0d.0"),
    ];
    for (row, kind, bdf) in rows {
        let setup = recorded_attach(row, Live::Recorded, bdf);
        assert!(
            setup.lock.local().is_ok(),
            "premise: the state directory holds the host's local record"
        );
        let (env, arena) = (Environment::detached(), arena());
        let station = Station {
            host: setup.host(),
            lock: &setup.lock,
            arena: &arena,
            registration: registration_tests::registered(&env, &arena),
            config: CONFIG,
            limits: limits(),
        };
        let run = std::panic::AssertUnwindSafe(|| {
            scripted(
                |_| {},
                |console| hold::<Scripted>(station, &Placement, Duration::from_secs(1), console),
            )
        });
        let refused = std::panic::catch_unwind(run).map(|(lines, _)| lines);
        let refusal = refused.expect_err("the holder refuses the entry");
        let words = refusal.downcast_ref::<String>().map(String::as_str);
        let expected = format!(
            "the holder's gate needs a volume that NVMe reservations guard, and the locked entry of kind {kind} takes no NVMe reservations"
        );
        assert_eq!(words, Some(expected.as_str()));
        let made = calls();
        assert!(
            !made.contains(&Call::Connect) && !made.contains(&Call::ConnectOptions),
            "{kind}: the native layer saw no connect: {made:?}"
        );
        assert!(!attached().contains(bdf), "{kind}");
    }
}
