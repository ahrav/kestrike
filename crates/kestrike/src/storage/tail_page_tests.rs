use super::layout::IO_UNIT;
use super::record::{Crc32c, HeaderMismatch, RecordConfig, RecordIdentity, ValidRecordConfig};
use super::tail_page::{OpenPage, RowMismatch, TAIL_ROWS, TailPlace, open_row, page_identity};

const UNIT: u64 = 0x0102_0304_05;
const SESSION: u64 = (7 << 32) | 2;
const ROWS: [(u64, &[u8]); 2] = [(0x1122_3344_5566_7788, b"tail"), (9, &[0xAB; 128])];
/// The count's two bytes, then 14 and 138 bytes of rows, behind a header of 116.
const PAYLOAD: usize = 2 + 14 + 138;
const HEADER: usize = 116;

fn config() -> ValidRecordConfig {
    RecordConfig { chunk_len: 8192 }.validate().unwrap()
}

fn place() -> TailPlace {
    TailPlace::new(UNIT).unwrap()
}

fn sealed() -> Vec<u8> {
    let (mut open, mut page) = (OpenPage::default(), vec![0xEE; IO_UNIT]);
    for (word, tail) in ROWS {
        assert!(open.push(&config(), &mut page, word, tail));
    }
    open.seal(
        Crc32c::detect(),
        &config(),
        &page_identity(place(), SESSION),
        &mut page,
    );
    page
}

/// The page's bytes from the format's table of offsets, with both crcs folded over the bytes laid here.
fn laid(rows: &[u8]) -> Vec<u8> {
    let crc = Crc32c::detect();
    let mut page = vec![0; IO_UNIT];
    let len = rows.len() as u32;
    page[..8].copy_from_slice(b"IMGCREC1");
    page[8..12].copy_from_slice(&3u32.to_le_bytes());
    page[16..24].copy_from_slice(b"IMGCTAIL");
    page[48..56].copy_from_slice(&UNIT.to_le_bytes());
    page[56..64].copy_from_slice(&SESSION.to_le_bytes());
    page[64..72].copy_from_slice(&UNIT.to_le_bytes());
    page[76..80].copy_from_slice(&len.to_le_bytes());
    page[80..84].copy_from_slice(&8192u32.to_le_bytes());
    page[84..88].copy_from_slice(&1u32.to_le_bytes());
    page[92..96].copy_from_slice(&len.to_le_bytes());
    page[HEADER..HEADER + rows.len()].copy_from_slice(rows);
    page[108..112].copy_from_slice(&crc.checksum(rows).to_le_bytes());
    let context = [&page[8..12], &page[16..80], &page[88..104], rows].concat();
    page[104..108].copy_from_slice(&crc.checksum(&context).to_le_bytes());
    let header = crc.checksum(&page[..HEADER]);
    page[12..16].copy_from_slice(&header.to_le_bytes());
    page
}

fn rows(count: u16, rows: &[(u64, &[u8])]) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    for (word, tail) in rows {
        bytes.extend_from_slice(&word.to_le_bytes());
        bytes.extend_from_slice(&(tail.len() as u16).to_le_bytes());
        bytes.extend_from_slice(tail);
    }
    bytes
}

fn read(page: &[u8], word: u64, len: u8) -> Result<Vec<u8>, RowMismatch> {
    let member = RecordIdentity {
        key: [1; 32],
        allocation: word,
        session: SESSION,
        version: 0,
    };
    let checks = (Crc32c::detect(), &config());
    open_row(checks, page, place(), (&member, SESSION, len)).map(<[u8]>::to_vec)
}

#[test]
fn a_sealed_page_holds_the_bytes_of_the_format_and_gives_each_member_its_own_row() {
    let page = sealed();
    let laid = laid(&rows(2, &ROWS));
    assert_eq!(rows(2, &ROWS).len(), PAYLOAD);
    assert_eq!(page.iter().zip(&laid).position(|(a, b)| a != b), None);
    for (word, tail) in ROWS {
        assert_eq!(read(&laid, word, tail.len() as u8), Ok(tail.to_vec()));
    }
}

/// Each page below passes both crcs of its header, so the rows alone decide.
#[test]
fn a_row_is_refused_by_its_word_its_length_and_the_page_s_own_count() {
    let first = ROWS[0].0;
    assert_eq!(read(&sealed(), first + 1, 4), Err(RowMismatch::Absent));
    assert_eq!(
        read(&sealed(), first, 5),
        Err(RowMismatch::Length { found: 4 })
    );
    for count in [0, 1, 3] {
        let page = laid(&rows(count, &ROWS));
        assert_eq!(
            read(&page, first, 4),
            Err(RowMismatch::Rows),
            "{count} rows"
        );
    }
    let mut long = rows(2, &ROWS);
    long[2 + 14 + 8] += 1;
    assert_eq!(read(&laid(&long), first, 4), Err(RowMismatch::Rows));
}

#[test]
fn a_damaged_or_a_foreign_page_gives_no_row() {
    let first = ROWS[0].0;
    for at in 0..IO_UNIT {
        let mut page = sealed();
        page[at] ^= 1;
        let read = read(&page, first, 4);
        match at {
            0..HEADER => assert!(
                matches!(read, Err(RowMismatch::Header(_))),
                "{at}: {read:?}"
            ),
            _ if at < HEADER + PAYLOAD => assert_eq!(read, Err(RowMismatch::Chunk), "{at}"),
            _ => assert_eq!(read, Ok(b"tail".to_vec()), "{at}: behind the record"),
        }
    }
    let other = TailPlace::new(UNIT + 1).unwrap();
    let member = RecordIdentity {
        key: [1; 32],
        allocation: first,
        session: SESSION,
        version: 0,
    };
    let checks = (Crc32c::detect(), &config());
    let page = sealed();
    let refused = open_row(checks, &page, other, (&member, SESSION, 4));
    let (expected, found) = (UNIT + 1, UNIT);
    let mismatch = HeaderMismatch::Allocation { expected, found };
    assert_eq!(refused, Err(RowMismatch::Header(mismatch)));
}

#[test]
fn a_page_takes_rows_to_its_last_byte_and_64_at_most() {
    let (config, mut page) = (config(), vec![0; IO_UNIT]);
    let mut open = OpenPage::default();
    for n in 0..u64::from(TAIL_ROWS) {
        assert!(open.push(&config, &mut page, n, &[1]), "row {n}");
    }
    assert!(!open.push(&config, &mut page, 64, &[1]), "a 65th row");
    // 28 rows of 138 bytes and one of 114 fill the 3,978 bytes behind the count.
    let mut open = OpenPage::default();
    for n in 0..28 {
        assert!(open.push(&config, &mut page, n, &[2; 128]), "row {n}");
    }
    let before = page.clone();
    assert!(!open.push(&config, &mut page, 28, &[3; 105]));
    assert_eq!((page == before, open.rows()), (true, 28));
    assert!(open.push(&config, &mut page, 28, &[3; 104]));
}
