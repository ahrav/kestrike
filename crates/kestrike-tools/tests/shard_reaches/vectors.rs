//! Shard values laid out by field. The expected SHA-256 words cover the entire value, including its zero padding.

pub(super) fn record(format: u16, reach: u8) -> Vec<u8> {
    let len = match format {
        2 | 5 => 259,
        3 | 6 => 267,
        4 | 7 => 313,
        _ => panic!("not a fixture format"),
    };
    let mut b = vec![0; len];
    b[..4].copy_from_slice(b"SHRD"); // Magic.
    b[4..6].copy_from_slice(&format.to_be_bytes()); // Format version.
    b[9] = 7; // Shard: bytes 6..10, big endian.
    b[13] = 1; // Generation: 10..14.
    b[14] = 5; // Active volume length, followed by its padded name.
    b[15..20].copy_from_slice(b"vol-a");
    b[43] = 11; // Owner: 36..44.
    b[47] = 1; // Attempt counter: 44..48.
    // No spare: its flag at 48, padded volume field at 49..71, host at 71..79 are zero.
    if format >= 5 {
        b[79] = 1; // Checkpoint present; slot at 80..84 stays zero.
        b[84..92].copy_from_slice(&0x1_0000_0002u64.to_be_bytes()); // Session.
        b[95] = 1; // Capture.
        b[99] = 1; // Units.
        b[100..108].copy_from_slice(&0x1_0000_0000u64.to_be_bytes()); // Wide cut.
    } // Otherwise the checkpoint flag, fields and cut stay zero.
    b[109] = 1; // Coverage pages: 108..110.
    b[110..114].copy_from_slice(&4096u32.to_be_bytes()); // Page cap.
    b[114..130].fill(0xab); // Namespace.
    // Empty ancestry: count at 130 and four zero suffixes (session, start, end, certified end).
    if matches!(format, 3 | 6) {
        b[266] = 12; // Standby host: 259..267.
    } else if matches!(format, 4 | 7) {
        // No standby; the label state at 268, ID at 269..285, binding's instance at 285..305
        // and execution at 305..313 all stay zero.
        b[267] = reach; // Reach tag.
    }
    b
}

#[test]
fn the_written_formats_name_their_own_reach_and_digest() {
    for (format, byte, expected) in [
        (
            2,
            0,
            "key=shard#7 shard=7 format=2 reach=shared source=by the format sha256=62048801e785b976dba977835c01752e5f8376ceea165da9000c09c26430a0dd",
        ),
        (
            3,
            0,
            "key=shard#7 shard=7 format=3 reach=shared source=by the format sha256=711baa974dbd69becdc513a883daa7eac023002651897aafd64e4e5158669015",
        ),
        (
            4,
            1,
            "key=shard#7 shard=7 format=4 reach=instance source=stated sha256=5bdecb1008d2b9d7f5a5e277846026eadf846c5686398b366dfb44f39487011c",
        ),
        (
            4,
            2,
            "key=shard#7 shard=7 format=4 reach=attached source=stated sha256=95cc4193b1f15e94411acac24de4f8972c484597a7338d3492435cc5efb3be8f",
        ),
        (
            5,
            0,
            "key=shard#7 shard=7 format=5 reach=shared source=by the format sha256=e2ab9222fbedf3dd9ff19e6730c09ff1c2d0a14256b9cdf6e7176a0c404baaa1",
        ),
        (
            6,
            0,
            "key=shard#7 shard=7 format=6 reach=shared source=by the format sha256=8cd65eb60d1de8f2f08de5b9ba1aefcc2eb0b8ecff621e42d41e834a1a9ed5ac",
        ),
        (
            7,
            1,
            "key=shard#7 shard=7 format=7 reach=instance source=stated sha256=b24c103acd60d2e683908a46aa53471604d13924ae2f624ef7a3392fb90b895f",
        ),
        (
            7,
            2,
            "key=shard#7 shard=7 format=7 reach=attached source=stated sha256=1036ebaffac5b93a5e1556ba976a0fd4113b0be9ea2205473bd3a557bd60319f",
        ),
    ] {
        let out = super::run(&super::single("shard#7", &record(format, byte)));
        let rows = String::from_utf8(out.stdout).unwrap();
        let why = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(i32::from(byte != 0)), "{why}");
        assert!(rows.lines().any(|row| row == expected), "{rows}");
        if byte != 0 {
            assert!(
                why.lines()
                    .last()
                    .unwrap()
                    .contains("single-host reach: shard#7"),
                "{why}"
            );
        }
    }
}
