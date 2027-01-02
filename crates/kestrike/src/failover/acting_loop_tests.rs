use super::*;

fn record(zone: u16, holder: u64) -> ActingLoop {
    ActingLoop {
        zone: Zone(zone),
        holder: Host::new(holder).unwrap(),
    }
}

/// The 16 bytes of zone 1 held by host 2, written out by hand: the magic, format 1, the zone and the holder,
/// big-endian. A codec in another byte order or with another field order fails here.
#[test]
fn a_record_encodes_as_its_sixteen_bytes_in_layout_order() {
    let bytes = [b'A', b'C', b'T', b'G', 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2];
    assert_eq!(record(1, 2).encode(), bytes);
    assert_eq!(ActingLoop::decode(&bytes), Ok(record(1, 2)));
    let wide = record(0x0102, 0x0304_0506_0708_090a);
    assert_eq!(
        wide.encode(),
        [b'A', b'C', b'T', b'G', 0, 1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
    );
    assert_eq!(ActingLoop::decode(&wide.encode()), Ok(wide));
    assert_eq!(ActingLoop::key(Zone(7)), "acting#7");
}

/// The decoder refuses in the order length, magic, version and then a zero holder.
#[test]
fn the_decoder_refuses_a_length_a_magic_a_version_and_a_zero_holder_in_that_order() {
    let good = record(1, 2).encode();
    let with = |at: usize, byte: u8| {
        let mut bytes = good.clone();
        bytes[at] = byte;
        bytes
    };
    let mut zeroed = good.clone();
    zeroed[8..].fill(0);
    let mut short_and_wrong = with(0, b'X');
    short_and_wrong.pop();
    let rows = [
        (good[..15].to_vec(), CodecError::Length),
        ([&good[..], &[0]].concat(), CodecError::Length),
        (short_and_wrong, CodecError::Length),
        (with(0, b'X'), CodecError::Magic),
        (
            {
                let mut both = with(3, b'X');
                both[5] = 2;
                both
            },
            CodecError::Magic,
        ),
        (with(5, 2), CodecError::Version),
        (with(4, 1), CodecError::Version),
        (
            {
                let mut both = zeroed.clone();
                both[5] = 2;
                both
            },
            CodecError::Version,
        ),
        (zeroed, CodecError::Field),
    ];
    for (bytes, refusal) in rows {
        let violation =
            "a value that is no record of a zone's acting loop decodes, or is refused out of order";
        assert_eq!(
            ActingLoop::decode(&bytes),
            Err(refusal),
            "{violation}: {bytes:?}"
        );
    }
}
