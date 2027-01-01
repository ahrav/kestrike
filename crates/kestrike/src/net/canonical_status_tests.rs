//! Whether `status` is canonical for `kind`. GET's ERROR carries a GET status, PUT ERROR any
//! status, both CANCEL kinds `Cancelled` or `TimedOut`, and every other kind zero.
//!
//! The base frame of each of the 27 kinds is the first committed version 5 vector of that kind
//! (`fuzz/corpus/frame`), which parses as it stands. The first two tests set the status field of every base to
//! every value from 0 through 31 and to `u16::MAX`, and the third to every value from 31 through `u16::MAX`.
//! Each leaves every other field canonical and compares what the frame code accepts with `listed`, a table
//! written here from the wire document (`net/frame.rs`: the 23 GET statuses are 1 to 23 and the seven PUT
//! statuses 24 to 30; `TimedOut` is 17 and `Cancelled` 18).
//!
//! - `the_parser_takes_exactly_the_listed_statuses_of_every_kind`: the status bytes are overwritten in the
//!   datagram and the header crc recomputed, so `parse` sees a frame whose status alone changed. A listed
//!   status parses to a header that carries it; any other is refused at the status field of that kind. The
//!   ordered checks (`checked`) give the same result, and the branch-light check (`canonical`) names the kind
//!   exactly for a listed status.
//! - `the_encoder_takes_exactly_the_listed_statuses_of_every_kind`: the parsed base header with the status
//!   set goes through `encode`. A listed status encodes to the bytes the parser test builds; any other is
//!   refused at the status field of that kind and no byte of the output is written.
//! - `every_number_past_the_listed_statuses_is_refused_for_every_kind`: every number from 31 through
//!   `u16::MAX`, none of which the table lists for any kind, goes through both steps above on every base:
//!   `parse` and `encode` each refuse it at the status field of the base's kind. The test keeps one buffer
//!   for each kind and recomputes its header crc with the frame code's crc; at the first and the last status
//!   the buffer must equal the base with that status under the bitwise crc.
//!
//! The tests hold no fixture with a destructor. The first two collect every disagreement into a list and
//! assert once, after the last frame, that the list is empty. The third checks on every frame that the table
//! lists no status from 31 on, counts its disagreements, keeps the first eight for the message, and asserts
//! after the last frame that the count is zero.

use super::datagram::{HEADER_LEN, HEADER_TAG_LEN};
use super::frame::tests::vectors;
use super::frame::{Field, FrameError, Header, Kind, canonical, checked, encode, parse};
use super::frame_tests::{crc, reseal};

/// Where the header holds the status, big-endian.
const STATUS_AT: usize = 120;
/// Where the header holds its crc, big-endian.
const HEADER_CRC_AT: usize = 160;
/// The header bytes the header crc covers, with the crc field zero.
const CRC_COVERED: usize = 176;

/// The statuses the first two tests try: every listed status, zero, the first unlisted number and the largest.
fn statuses() -> impl Iterator<Item = u16> {
    (0..=31).chain([u16::MAX])
}

/// The document's table: whether a frame of the kind numbered `kind` carries `status`.
fn listed(kind: u8, status: u16) -> bool {
    match kind {
        // GET's ERROR: the 23 GET statuses.
        10 => (1..=23).contains(&status),
        // PUT ERROR: the GET statuses and the seven PUT statuses.
        19 => (1..=30).contains(&status),
        // CANCEL and PUT CANCEL: TimedOut or Cancelled.
        11 | 20 => status == 17 || status == 18,
        _ => status == 0,
    }
}

fn bases() -> Vec<(Kind, Header, Vec<u8>)> {
    let mut bases: Vec<(Kind, Header, Vec<u8>)> = Vec::new();
    for (name, bytes) in vectors() {
        let header = match parse(crc(), &bytes, false) {
            Ok(frame) => frame.header(),
            Err(error) => panic!("premise canonical-base: the vector {name} is refused: {error:?}"),
        };
        if bases.iter().all(|(kind, _, _)| *kind != header.kind) {
            bases.push((header.kind, header, bytes));
        }
    }
    bases.sort_by_key(|(kind, _, _)| *kind as u8);
    let kinds: Vec<u8> = bases.iter().map(|(kind, _, _)| *kind as u8).collect();
    assert_eq!(
        kinds,
        (1..=29)
            .filter(|kind| !matches!(kind, 6 | 9))
            .collect::<Vec<u8>>(),
        "premise every-kind: the vectors hold a canonical frame of each of the 27 kinds"
    );
    bases
}

fn body_of(kind: Kind, base: &[u8]) -> &[u8] {
    let lead = if kind == Kind::PutData {
        HEADER_TAG_LEN
    } else {
        0
    };
    &base[HEADER_LEN + lead..]
}

/// `base` with its status bytes set to `status` and its header crc recomputed.
fn with_status(base: &[u8], status: u16) -> Vec<u8> {
    let mut bytes = base.to_vec();
    bytes[STATUS_AT..STATUS_AT + 2].copy_from_slice(&status.to_be_bytes());
    reseal(&mut bytes);
    bytes
}

fn status_refused(kind: Kind) -> FrameError {
    FrameError::Field {
        kind,
        field: Field::Status,
    }
}

#[test]
fn the_parser_takes_exactly_the_listed_statuses_of_every_kind() {
    let mut wrong = Vec::new();
    let mut tried = 0;
    for (kind, header, base) in bases() {
        for status in statuses() {
            tried += 1;
            let bytes = with_status(&base, status);
            let got = parse(crc(), &bytes, false).map(|frame| frame.header());
            let ordered = checked(crc(), &bytes, false).map(|frame| frame.header());
            let (head, body) = bytes
                .split_first_chunk::<HEADER_LEN>()
                .expect("premise: a vector holds a whole header");
            let fast = canonical(head, body);
            let want = if listed(kind as u8, status) {
                Ok(Header { status, ..header })
            } else {
                Err(status_refused(kind))
            };
            if got != want || ordered != want || fast != listed(kind as u8, status).then_some(kind)
            {
                wrong.push(format!(
                    "{kind:?} with status {status}: parse gave {got:?}, the ordered checks {ordered:?}, the branch-light check {fast:?}"
                ));
            }
        }
    }
    assert_eq!(tried, 27 * 33, "every kind met every status");
    assert!(
        wrong.is_empty(),
        "the parser takes a status exactly when the kind lists it: {wrong:#?}"
    );
}

#[test]
fn the_encoder_takes_exactly_the_listed_statuses_of_every_kind() {
    const UNWRITTEN: [u8; HEADER_LEN] = [0x5A; HEADER_LEN];
    let mut wrong = Vec::new();
    let mut tried = 0;
    for (kind, header, base) in bases() {
        let body = body_of(kind, &base);
        for status in statuses() {
            tried += 1;
            let mut out = UNWRITTEN;
            let got = encode(crc(), &Header { status, ..header }, [body, &[]], &mut out);
            let want = if listed(kind as u8, status) {
                (Ok(()), with_status(&base, status)[..HEADER_LEN].to_vec())
            } else {
                (Err(status_refused(kind)), UNWRITTEN.to_vec())
            };
            if (got, out.to_vec()) != want {
                wrong.push(format!(
                    "{kind:?} with status {status}: encode gave {got:?}, header bytes {}",
                    if out == UNWRITTEN {
                        "unwritten"
                    } else {
                        "written"
                    }
                ));
            }
        }
    }
    assert_eq!(tried, 27 * 33, "every kind met every status");
    assert!(
        wrong.is_empty(),
        "the encoder takes a status exactly when the kind lists it: {wrong:#?}"
    );
}

#[test]
fn every_number_past_the_listed_statuses_is_refused_for_every_kind() {
    const UNWRITTEN: [u8; HEADER_LEN] = [0x5A; HEADER_LEN];
    let crc = crc();
    // Writes `status` into `frame` and recomputes its header crc with the frame code's crc.
    let restatus = |frame: &mut [u8], status: u16| {
        frame[STATUS_AT..STATUS_AT + 2].copy_from_slice(&status.to_be_bytes());
        frame[HEADER_CRC_AT..HEADER_CRC_AT + 4].fill(0);
        let sealed = crc.checksum(&frame[..CRC_COVERED]);
        frame[HEADER_CRC_AT..HEADER_CRC_AT + 4].copy_from_slice(&sealed.to_be_bytes());
    };
    let mut wrong = Vec::new();
    let (mut tried, mut failures) = (0u32, 0u32);
    for (kind, header, base) in bases() {
        let body = body_of(kind, &base);
        // One buffer holds the kind's frame through the sweep.
        let mut bytes = base.clone();
        for status in 31..=u16::MAX {
            assert!(
                !listed(kind as u8, status),
                "premise: the table lists no status from 31 on"
            );
            tried += 1;
            restatus(&mut bytes, status);
            if status == 31 || status == u16::MAX {
                assert!(
                    bytes == with_status(&base, status),
                    "premise: the reused frame of {kind:?} at status {status} is the base with that status under the bitwise header crc"
                );
            }
            let parsed = parse(crc, &bytes, false).map(|frame| frame.header());
            let mut out = UNWRITTEN;
            let encoded = encode(crc, &Header { status, ..header }, [body, &[]], &mut out);
            let refused = status_refused(kind);
            if parsed != Err(refused) || encoded != Err(refused) || out != UNWRITTEN {
                failures += 1;
                if wrong.len() < 8 {
                    wrong.push(format!(
                        "{kind:?} with status {status}: parse gave {parsed:?}, encode gave {encoded:?}, header bytes {}",
                        if out == UNWRITTEN {
                            "unwritten"
                        } else {
                            "written"
                        }
                    ));
                }
            }
        }
    }
    assert_eq!(
        tried,
        27 * (u32::from(u16::MAX) - 30),
        "every kind met every number from 31 through u16::MAX"
    );
    assert!(
        failures == 0,
        "{failures} frames with a status past the listed ones were taken or refused elsewhere; the first: {wrong:#?}"
    );
}
