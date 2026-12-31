//! Hand-framed requests and replies at the local caller boundary.

use std::io::ErrorKind::{Interrupted, WouldBlock};
use std::io::{self, Read};

use super::{Attachment, CallId, Code, Descriptor, Export, Op, PortError, Reply, Requests};
use crate::instrument::allocations;

const WRITE: [u8; 40] = [
    1, 0, 0, 0, // version
    17, 0, 0, 0, 0, 0, 0, 0, // attachment
    1, 0, 0, 0, 0, 0, 0, 0, // serial
    7, 0, 0, 0, // tag
    1, 32, 0, 0, // WRITE | FUA (bit 13)
    8, 0, 0, 0, // sectors
    8, 0, 0, 0, 0, 0, 0, 0, // start sector
];
const DATA: [u8; 32] = [
    17, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0,
    0,
];
const NAME: Attachment = Attachment(17);
const HELD: CallId = CallId {
    attachment: NAME,
    serial: 1,
    tag: 7,
};
const STAMP: [u8; 4096] = [0xa5; 4096];

fn bank(n: usize) -> Box<[u8]> {
    vec![0; n].into_boxed_slice()
}

#[test]
fn split_write_reaches_one_call_in_blocks() {
    let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
    assert!(requests.next(&mut &WRITE[..12]).unwrap().is_none());
    assert!(requests.next(&mut &WRITE[12..]).unwrap().is_none());
    assert!(requests.next(&mut &STAMP[..2813]).unwrap().is_none());
    let mut last = &STAMP[2813..];
    let call = requests.next(&mut last).unwrap().unwrap();
    let req = call.request;
    assert_eq!((req.lba(), req.bytes(), req.op()), (1, 4096, Op::Write));
    assert_eq!(req.id(), HELD);
    assert_eq!(call.body, STAMP);
    assert!(last.is_empty());
    assert!(matches!(requests.next(&mut &WRITE[..]), Err(PortError::Stale(id)) if id == req.id()));
}

#[test]
fn another_version_is_refused_at_its_own_word() {
    for version in [0_u32, 2, 0x0100_0001] {
        let word = version.to_le_bytes();
        let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
        assert!(requests.next(&mut &word[..3]).unwrap().is_none());
        // The rest of its header may never come, since another version's can be shorter. The refusal
        // stands also behind the bytes of a whole header.
        for input in [&word[3..], &WRITE[4..], &STAMP] {
            let refused = requests.next(&mut &input[..]);
            assert!(matches!(refused, Err(PortError::Version(found)) if found == version));
        }
    }
}

#[test]
fn reply_preserves_attachment_serial_and_tag() {
    for (other, byte, value, reason) in [
        (
            CallId {
                attachment: Attachment(18),
                ..HELD
            },
            0,
            18,
            "foreign attachment",
        ),
        (CallId { serial: 2, ..HELD }, 8, 2, "another serial"),
        (CallId { tag: 9, ..HELD }, 16, 9, "another tag"),
    ] {
        let end = Reply {
            id: other,
            code: Code::Data,
            raw: 0,
            transferred: Some(4096),
            loss: false,
        };
        let mut expected = DATA;
        expected[byte] = value;
        let wire = end.header();
        assert_ne!(
            wire[..20],
            DATA[..20],
            "{reason} must not name the held call"
        );
        assert_eq!(wire, expected);
        assert_eq!(Reply { id: HELD, ..end }.header(), DATA);
    }
}

#[test]
fn bad_request_headers_refuse_before_body() {
    for (offset, bytes, reason) in [
        (24, &[4][..], "unknown operation"),
        (24, &[2][..], "flush with length"),
        (28, &[7][..], "unaligned length"),
        (28, &[8, 1][..], "33 blocks"),
        (28, &[0][..], "empty write"),
        (32, &[9][..], "unaligned start"),
        (32, &[0, 2][..], "start at export end"),
        (
            32,
            &[248, 255, 255, 255, 255, 255, 255, 255][..],
            "sector sum wraps",
        ),
    ] {
        let mut head = WRITE;
        head[offset..offset + bytes.len()].copy_from_slice(bytes);
        // The export has room for 33 blocks, so their number alone refuses them.
        let mut requests = Requests::open(Export::new(NAME, 64).unwrap(), bank(131_072)).unwrap();
        assert!(
            matches!(requests.next(&mut &head[..]), Err(PortError::Shape(id)) if id.tag == 7),
            "{reason}"
        );
        assert!(
            requests.next(&mut &WRITE[..]).is_err(),
            "{reason}: the refusal stands"
        );
    }
    let mut head = WRITE;
    head[32] = 248;
    let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
    assert!(requests.next(&mut &head[..]).unwrap().is_none());
    let call = requests.next(&mut &STAMP[..]).unwrap().unwrap();
    assert_eq!(call.request.lba(), 31);
    head[12] = 2;
    head[28] = 16;
    assert!(
        matches!(requests.next(&mut &head[..]), Err(PortError::Shape(id)) if id.serial == 2 && id.tag == 7),
        "range starts inside and ends beyond the export"
    );

    let export = Export::new(NAME, (1 << 52) - 1).unwrap();
    assert!(matches!(
        export.request(
            HELD,
            Descriptor {
                op_flags: 1,
                sectors: 8,
                sector: (1 << 55) - 8
            }
        ),
        Err(PortError::Shape(_))
    ));
    let mut old = WRITE;
    old[4] = 16;
    let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
    assert!(
        matches!(requests.next(&mut &old[..]), Err(PortError::Stale(id)) if id.attachment == Attachment(16))
    );
    let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
    let mut read = WRITE;
    read[12] = 2;
    read[24..26].fill(0);
    assert!(requests.next(&mut &read[..]).unwrap().is_some());
    assert!(matches!(requests.next(&mut &WRITE[..]), Err(PortError::Stale(id)) if id.serial == 1));
}

#[test]
fn flush_and_zero_ranges_have_no_write_body() {
    for (flags, sectors, start, expected, lba) in [
        (2u32, 0, 0, Op::Flush, 0),
        (2, 0, u64::MAX, Op::Flush, 0),
        (3, 8, 8, Op::Discard, 1),
        (5, 8, 8, Op::WriteZeroes, 1),
        (0x8005, 8, 8, Op::WriteZeroes, 1),
    ] {
        let mut head = WRITE;
        head[24..28].copy_from_slice(&flags.to_le_bytes());
        head[28] = sectors;
        head[32..].copy_from_slice(&start.to_le_bytes());
        let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
        let call = requests.next(&mut &head[..]).unwrap().unwrap();
        assert_eq!((call.request.op(), call.request.lba()), (expected, lba));
        assert!(call.body.is_empty());
    }
}

#[test]
fn work_and_space_stop_at_one_maximum_frame() {
    let export = Export::new(NAME, 32).unwrap();
    assert!(matches!(
        Requests::open(export, bank(131_071)),
        Err(PortError::Space)
    ));
    let mut requests = Requests::open(export, bank(131_072)).unwrap();
    let mut stream = WRITE.to_vec();
    stream[28..32].copy_from_slice(&[0, 1, 0, 0]);
    stream[32] = 0;
    stream.extend_from_slice(&[0x54; 131_072]);
    stream.extend_from_slice(&WRITE);
    let mut bytes = stream.as_slice();
    let before = allocations();
    assert!(requests.next(&mut bytes).unwrap().is_none());
    assert_eq!(bytes.len(), 131_072 + 40, "one header turn");
    let call = requests.next(&mut bytes).unwrap().unwrap();
    assert_eq!(bytes, WRITE, "one body turn leaves the next frame alone");
    assert_eq!((call.request.lba(), call.request.bytes()), (0, 131_072));
    assert!(call.body.iter().all(|&byte| byte == 0x54));
    assert_eq!(allocations(), before, "no allocations during a frame turn");
}

#[test]
fn a_short_write_body_is_not_a_call() {
    let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
    assert!(requests.next(&mut &WRITE[..]).unwrap().is_none());
    assert!(
        requests.next(&mut &STAMP[..4095]).unwrap().is_none(),
        "4095 bytes are not a whole write"
    );
    assert!(
        matches!(requests.next(&mut &[][..]), Err(PortError::Stream(e)) if e.kind() == io::ErrorKind::UnexpectedEof)
    );
}

/// A stream whose every read ends with this error.
struct Refuses(io::ErrorKind);
impl Read for Refuses {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(self.0.into())
    }
}

#[test]
fn an_interrupted_read_is_neither_progress_nor_an_end() {
    let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
    assert!(requests.next(&mut &WRITE[..12]).unwrap().is_none());
    assert!(requests.next(&mut Refuses(Interrupted)).unwrap().is_none());
    assert!(requests.next(&mut &WRITE[12..]).unwrap().is_none());
    assert!(requests.next(&mut Refuses(Interrupted)).unwrap().is_none());
    assert_eq!(requests.next(&mut &STAMP[..]).unwrap().unwrap().body, STAMP);
}

#[test]
fn a_read_that_would_block_keeps_the_held_prefix() {
    let waits = |requests: &mut Requests| match requests.next(&mut Refuses(WouldBlock)) {
        Err(PortError::Stream(e)) => e.kind() == WouldBlock,
        _ => false,
    };
    let mut requests = Requests::open(Export::new(NAME, 32).unwrap(), bank(131_072)).unwrap();
    assert!(requests.next(&mut &WRITE[..12]).unwrap().is_none());
    assert!(waits(&mut requests), "within a header");
    assert!(requests.next(&mut &WRITE[12..]).unwrap().is_none());
    assert!(requests.next(&mut &STAMP[..2813]).unwrap().is_none());
    assert!(waits(&mut requests), "within a body");
    let mut tail = STAMP[2813..].to_vec();
    let mut next = WRITE;
    next[12] = 2; // the next call's serial
    tail.extend_from_slice(&next);
    let mut left = tail.as_slice();
    let call = requests.next(&mut left).unwrap().unwrap();
    assert_eq!(left, next, "a body turn leaves the next frame alone");
    assert_eq!((call.request.id(), call.request.lba()), (HELD, 1));
    assert_eq!(call.body, STAMP);
}

#[test]
fn reply_words_distinguish_damage_from_done_and_short_from_loss() {
    for (code, raw, transferred, loss, words) in [
        (Code::Data, 0, Some(4096), false, [0, 0, 4096]),
        (Code::Done, 0, Some(4096), false, [1, 0, 4096]),
        (Code::RingFull, 0, None, false, [0x8000_0002, 0, 0]),
        (Code::RangeFull, 0, None, false, [0x8000_0003, 0, 0]),
        (Code::Fenced, 0, None, false, [0x8000_0004, 0, 0]),
        (Code::Damage, 0, None, false, [0x8000_0005, 0, 0]),
        (Code::BadRequest, 0, None, false, [0x8000_0006, 0, 0]),
        (Code::Short, 0x1281, Some(4095), false, [7, 0x1281, 4095]),
        (
            Code::Short,
            0x1281,
            Some(4095),
            true,
            [0x4000_0007, 0x1281, 4095],
        ),
        (Code::Failed, 0, Some(0), false, [8, 0, 0]),
        (Code::Lost, 0, None, true, [0xc000_0009, 0, 0]),
        (
            Code::Uncertain,
            0x2482,
            None,
            false,
            [0x8000_000a, 0x2482, 0],
        ),
    ] {
        let mut expected = DATA;
        expected[20..].copy_from_slice(words.map(u32::to_le_bytes).as_flattened());
        assert_eq!(
            Reply {
                id: HELD,
                code,
                raw,
                transferred,
                loss
            }
            .header(),
            expected,
            "{code:?} reply word"
        );
    }
}

#[test]
fn wide_fields_keep_their_high_halves() {
    let mut head = WRITE;
    head[8] = 1; // attachment 2^32 + 17
    head[16] = 1; // serial 2^32 + 1
    head[23] = 1; // tag 2^24 + 7
    head[36] = 1; // start sector 2^32 + 8
    let id = CallId {
        attachment: Attachment(4_294_967_313),
        serial: 4_294_967_297,
        tag: 16_777_223,
    };
    let export = Export::new(id.attachment, 536_870_914).unwrap();
    let mut requests = Requests::open(export, bank(131_072)).unwrap();
    assert!(requests.next(&mut &head[..]).unwrap().is_none());
    let request = requests.next(&mut &STAMP[..]).unwrap().unwrap().request;
    assert_eq!((request.id(), request.lba()), (id, 536_870_913));
    let end = Reply {
        id,
        code: Code::Done,
        raw: 0,
        transferred: Some(4096),
        loss: false,
    };
    assert_eq!(end.header()[..20], head[4..24]);
    for (attachment, blocks) in [(0, 32), (17, 0), (17, 1 << 52)] {
        assert!(Export::new(Attachment(attachment), blocks).is_none());
    }
}
