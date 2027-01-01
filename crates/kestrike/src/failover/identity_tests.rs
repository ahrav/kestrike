use super::identity::{
    Epoch, Exhid, Field, IdentityError, Incarnation, Key, MAX_VOLUME_LEN, Split, is_az, is_volume,
    is_volume_field,
};

/// The largest usable epoch and incarnation.
const FIELD_MAX: u32 = 0xFFFF_FFFE;

fn epoch(e: u32) -> Epoch {
    Epoch::new(e).unwrap()
}

/// The maximum usable epoch and incarnation encode to the maximum usable key, decode back, and order above every smaller key.
#[test]
fn the_maximum_usable_values_encode_decode_and_compare() {
    let key = Key::new(epoch(FIELD_MAX), Incarnation::new(FIELD_MAX).unwrap());
    assert_eq!(key.encode(), 0xFFFF_FFFE_FFFF_FFFE);
    assert_eq!(Key::decode(key.encode()), Ok(key));
    let smaller = Key::new(epoch(FIELD_MAX - 1), Incarnation::new(FIELD_MAX).unwrap());
    assert!(smaller < key);
    assert!(
        Key::new(epoch(1), Incarnation::new(FIELD_MAX).unwrap())
            < Key::decode(2 << 32 | 1).unwrap()
    );
}

/// The raw-key refusals `decode` must make: each zero or reserved field refuses by its own name, and a key whose epoch
/// and incarnation are both out of range names the epoch.
fn refuses_by_field(decode: impl Fn(u64) -> Result<Key, IdentityError>) {
    assert_eq!(
        decode(1 << 32),
        Err(IdentityError::Zero(Field::Incarnation))
    );
    assert_eq!(decode(0), Err(IdentityError::Zero(Field::Epoch)));
    assert_eq!(decode(7), Err(IdentityError::Zero(Field::Epoch)));
    assert_eq!(
        decode(0xFFFF_FFFF << 32 | 1),
        Err(IdentityError::Reserved(Field::Epoch))
    );
    assert_eq!(
        decode(1 << 32 | 0xFFFF_FFFF),
        Err(IdentityError::Reserved(Field::Incarnation))
    );
    assert_eq!(decode(u64::MAX), Err(IdentityError::Reserved(Field::Epoch)));
}

/// `decode(1 << 32)` names the zero incarnation; a zero or reserved epoch refuses by its field, and the epoch field is checked before the incarnation.
#[test]
fn zero_reserved_and_malformed_keys_refuse_by_field() {
    refuses_by_field(Key::decode);
    assert_eq!(
        Epoch::new(0xFFFF_FFFF),
        Err(IdentityError::Reserved(Field::Epoch))
    );
    assert_eq!(
        Incarnation::new(0),
        Err(IdentityError::Zero(Field::Incarnation))
    );
}

/// The negative control "the incarnation checked first": a decoder that builds the incarnation field before the epoch
/// field refuses the all-zero key as a zero incarnation, so the refusal fixtures reject it at `decode(0)`, which must
/// name the epoch.
#[test]
#[should_panic(expected = "left: Err(Zero(Incarnation))\n right: Err(Zero(Epoch))")]
fn negative_control_a_decode_that_checks_the_incarnation_first_names_the_wrong_field() {
    refuses_by_field(|raw| {
        let incarnation = Incarnation::new(raw as u32)?;
        let epoch = Epoch::new((raw >> 32) as u32)?;
        Ok(Key::new(epoch, incarnation))
    });
}

/// A zero EXHID refuses; any other 16 bytes are kept exactly.
#[test]
fn a_zero_exhid_refuses() {
    assert_eq!(Exhid::new([0; 16]), Err(IdentityError::ExhidZero));
    let mut bytes = [0; 16];
    bytes[15] = 1;
    assert_eq!(Exhid::new(bytes).unwrap().bytes(), bytes);
}

#[test]
fn an_az_name_is_1_to_63_bytes_of_lowercase_letters_digits_and_hyphens() {
    let (longest, too_long) = ("a".repeat(63), "a".repeat(64));
    for name in ["us-east-1a", "us-west-2-lax-1a", "0", "-", &longest] {
        assert!(is_az(name), "{name:?}");
    }
    let refused = [
        "",
        &too_long,
        "US-EAST-1A",
        "us_east_1a",
        "us east",
        "us-east-1a\n",
        "us\u{7f}east",
        "us-east-\u{e9}",
    ];
    for name in refused {
        assert!(!is_az(name), "{name:?}");
    }
}

/// The volume grammar read one byte at a time: `len` in `5..=21`, `vol-`, then lowercase hexadecimal digits up to
/// `len` and zero bytes after it.
fn volume_grammar(len: u8, name: &[u8; MAX_VOLUME_LEN]) -> bool {
    let used = usize::from(len);
    let digit = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
    (5..=MAX_VOLUME_LEN).contains(&used)
        && name.starts_with(b"vol-")
        && name
            .iter()
            .enumerate()
            .skip(4)
            .all(|(at, &c)| match at < used {
                true => digit(c),
                false => c == 0,
            })
}

/// The lane check of a volume field agrees with the bytewise grammar for every length byte and for every value of
/// every name byte in a valid name of that length, so each lane, the last byte and the prefix are checked on their
/// own; `is_volume` agrees with the grammar on the name each field's first bytes spell and refuses longer names.
#[test]
fn the_volume_field_check_agrees_with_the_bytewise_grammar_at_every_length_and_byte() {
    agrees_with_the_bytewise_grammar(is_volume_field);
    assert!(is_volume("vol-0123456789abcdef0"));
    assert!(!is_volume("vol-0123456789abcdef01"));
}

/// Compares `field` with [`volume_grammar`] at every length byte, for every value of every byte of a field that
/// holds `vol-` and hexadecimal digits up to that length, and compares `is_volume` with the grammar on the first
/// bytes of each field that are UTF-8.
///
/// The second pass sets the digit at position `at` to `b"0123456789abcdef"[(at + len) % 16]`, so a position holds
/// one digit for each length. In the field comparison a position is a digit position at the valid lengths
/// `at + 1..=21`: positions 4 and 5 hold all 16 digits there, and each later position holds `21 - at` of them.
/// Every length byte from 21 to 255 spells a 21-byte name, so in the name comparison each digit position holds
/// all 16 digits.
fn agrees_with_the_bytewise_grammar(field: impl Fn(u8, &[u8; MAX_VOLUME_LEN]) -> bool) {
    for shifted in [false, true] {
        let (mut fields, mut admitted, mut names) = (0_usize, 0_usize, 0_usize);
        for len in 0..=u8::MAX {
            let used = usize::from(len);
            let shift = if shifted { used } else { 0 };
            let mut name = [0; MAX_VOLUME_LEN];
            name[..4].copy_from_slice(b"vol-");
            for (at, byte) in name.iter_mut().enumerate().skip(4) {
                if at < used {
                    *byte = b"0123456789abcdef"[(at + shift) % 16];
                }
            }
            assert_eq!(
                field(len, &name),
                (5..=MAX_VOLUME_LEN).contains(&used),
                "len {len}"
            );
            for at in 0..MAX_VOLUME_LEN {
                for byte in 0..=u8::MAX {
                    let mut changed = name;
                    changed[at] = byte;
                    let want = volume_grammar(len, &changed);
                    assert_eq!(
                        field(len, &changed),
                        want,
                        "len {len} byte {at} = {byte:#04x}"
                    );
                    fields += 1;
                    admitted += usize::from(want);
                    let mut padded = [0; MAX_VOLUME_LEN];
                    let text = &changed[..used.min(MAX_VOLUME_LEN)];
                    padded[..text.len()].copy_from_slice(text);
                    if let Ok(text) = core::str::from_utf8(text) {
                        let want = volume_grammar(text.len() as u8, &padded);
                        assert_eq!(is_volume(text), want, "name {text:?}");
                        names += 1;
                    }
                }
            }
        }
        // 256 lengths, 21 positions and 256 values make the fields. For each length from 5 to 21 the grammar
        // admits 16 values at each digit position and one value at each other position. `names` counts every
        // field whose changed byte lies outside the first `min(len, 21)` bytes or is ASCII. In either case, the
        // prefix is valid UTF-8.
        assert_eq!(
            (fields, admitted, names),
            (1_376_256, 2_652, 717_696),
            "shifted {shifted}"
        );
    }
}

/// A lane check that omits the term clearing a lane whose own bit 7 is set, so a digit byte with bit 7 added
/// counts as a digit. The first such field the comparison reaches is `vol-` followed by `0xb0` at length 5, which
/// the bytewise grammar refuses.
#[test]
#[should_panic(expected = "len 5 byte 4 = 0xb0\n  left: true\n right: false")]
fn negative_control_a_lane_check_that_keeps_a_high_bit_lane_admits_a_non_digit_byte() {
    agrees_with_the_bytewise_grammar(|len, name| {
        const fn lanes(byte: u8) -> u128 {
            u128::from_ne_bytes([byte; 16])
        }
        const HIGH: u128 = lanes(0x80);
        let digits = u32::from(len).wrapping_sub(4);
        let w = u128::from_le_bytes(core::array::from_fn(|at| name[4 + at]));
        let last = name[MAX_VOLUME_LEN - 1];
        let v = w & lanes(0x7F);
        let hex = ((v.wrapping_add(lanes(0x50)) & !v.wrapping_add(lanes(0x46)))
            | (v.wrapping_add(lanes(0x1F)) & !v.wrapping_add(lanes(0x19))))
            & HIGH;
        let used = match digits {
            0..16 => (1 << (8 * digits)) - 1,
            _ => u128::MAX,
        };
        let last_ok = match digits {
            17 => last.wrapping_sub(b'0') < 10 || last.wrapping_sub(b'a') < 6,
            _ => last == 0,
        };
        (1..=17).contains(&digits)
            && name[..4] == *b"vol-"
            && (hex | !used) & HIGH == HIGH
            && w & !used == 0
            && last_ok
    });
}

/// The written grammar supplies each case's expected result independently of the three predicates.
#[test]
fn named_fields_and_names_get_the_answers_the_grammar_states() {
    let cases: [(&str, bool); 14] = [
        ("vol-0", true),
        ("vol-f", true),
        ("vol-0123456789abcdef", true),
        ("vol-0123456789abcdef0", true),
        ("vol-", false),
        ("vol", false),
        ("", false),
        ("vol-g", false),
        ("vol-0123456789abcdeg", false),
        ("vol-0123456789abcdefg", false),
        ("vol-A", false),
        ("Vol-0", false),
        ("vol_0", false),
        ("vol-0123456789abcdef01", false),
    ];
    let mut wrong = Vec::new();
    for (name, expected) in cases {
        let mut field = [0; MAX_VOLUME_LEN];
        let held = name.len().min(MAX_VOLUME_LEN);
        field[..held].copy_from_slice(&name.as_bytes()[..held]);
        let len = name.len() as u8;
        let answers = (
            is_volume(name),
            is_volume_field(len, &field),
            volume_grammar(len, &field),
        );
        if answers != (expected, expected, expected) {
            wrong.push((name, expected, answers));
        }
    }
    // A valid volume field requires zero padding after the declared name length.
    let mut trailing = [0; MAX_VOLUME_LEN];
    trailing[..5].copy_from_slice(b"vol-9");
    trailing[7] = b'0';
    let trailing = (is_volume_field(5, &trailing), volume_grammar(5, &trailing));
    assert!(
        wrong.is_empty(),
        "(name, expected, (is_volume, is_volume_field, grammar)): {wrong:?}"
    );
    assert_eq!(trailing, (false, false));
}

/// `is_volume` must reject a 261-byte name even though its length truncates to 5 as a `u8`, a valid field length.
#[test]
fn a_name_longer_than_the_field_is_refused_at_every_length_up_to_300() {
    let mut admitted = Vec::new();
    for len in MAX_VOLUME_LEN + 1..=300 {
        let mut name = String::from("vol-");
        while name.len() < len {
            name.push(char::from(b"0123456789abcdef"[name.len() % 16]));
        }
        if is_volume(&name) {
            admitted.push(len);
        }
    }
    assert!(
        admitted.is_empty(),
        "is_volume admitted names of {admitted:?} bytes"
    );
}

const DRIVE: &str = "vol-0123456789abcd";

#[test]
fn a_range_s_name_and_place_are_the_literals_of_the_stored_rule() {
    const CAPACITY: u64 = 5_625_000_000_000;
    let two = 2_812_129_837_056;
    let three = 1_874_753_224_704;
    let four = 1_405_528_047_616;
    let table: [(&str, u8, u8, u64, u64); 9] = [
        ("vol-0123456789abcd20", 2, 0, 0, two),
        ("vol-0123456789abcd21", 2, 1, 2_812_129_837_056, two),
        ("vol-0123456789abcd30", 3, 0, 0, three),
        ("vol-0123456789abcd31", 3, 1, 1_874_753_224_704, three),
        ("vol-0123456789abcd32", 3, 2, 3_749_506_449_408, three),
        ("vol-0123456789abcd40", 4, 0, 0, four),
        ("vol-0123456789abcd41", 4, 1, 1_405_528_047_616, four),
        ("vol-0123456789abcd42", 4, 2, 2_811_056_095_232, four),
        ("vol-0123456789abcd43", 4, 3, 4_216_584_142_848, four),
    ];
    for (name, count, index, base, length) in table {
        let (drive, split) = Split::of(name).unwrap_or_else(|| panic!("{name} is a range"));
        assert_eq!(
            (drive, split.count(), split.index()),
            (DRIVE, count, index),
            "{name}"
        );
        assert_eq!(Split::new(count, index), Some(split), "{name}");
        assert_eq!(split.name(DRIVE).as_deref(), Some(name));
        assert_eq!(split.span(CAPACITY), Some((base, length)), "{name}");
        assert!(base + length <= CAPACITY, "{name}");
        assert_eq!(length % (1 << 30), 0, "{name}");
    }
}

#[test]
fn every_string_but_a_drive_s_name_a_count_and_an_index_below_it_is_no_range() {
    let none = [
        DRIVE,
        "vol-0123456789abc20",
        "vol-0123456789abcde20",
        "vol-0123456789abcdef20",
        "vol-0123456789abcd2",
        "vol-0123456789abcd200",
        "vol-0123456789abcd00",
        "vol-0123456789abcd10",
        "vol-0123456789abcd88",
        "vol-0123456789abcd90",
        "vol-0123456789abcd90",
        "vol-0123456789abcd22",
        "vol-0123456789abcd23",
        "vol-0123456789abcd33",
        "vol-0123456789abcd39",
        "vol-0123456789abcd44",
        "vol-0123456789abcd2a",
        "vol-0123456789abcd2f",
        "vol-0123456789abcda0",
        "vol-0123456789ABCD20",
        "vol-0123456789abcg20",
        "vol_0123456789abcd20",
        "xol-0123456789abcd20",
        "0123456789abcd20vol-",
        " vol-0123456789abcd2",
        "vol-0123456789abcd2 ",
        "vol-0123456789abc\n20",
        "vol-0123456789ab\u{e9}20",
        "vol-20",
        "vol-",
        "",
    ];
    let read: Vec<_> = none
        .iter()
        .filter(|name| Split::of(name).is_some())
        .collect();
    assert!(read.is_empty(), "read as a range: {read:?}");
    let refused = [
        (0, 0),
        (1, 0),
        (9, 0),
        (2, 2),
        (3, 3),
        (4, 4),
        (8, 8),
        (4, 255),
        (255, 0),
    ];
    for (count, index) in refused {
        assert_eq!(Split::new(count, index), None, "{count} {index}");
    }
}

#[test]
fn a_range_s_name_gives_one_drive_count_and_index_also_where_the_drive_s_name_ends_in_both() {
    let drives = [
        DRIVE,
        "vol-00000000000021",
        "vol-ffffffffffff43",
        "vol-20202020202020",
    ];
    let mut seen = std::collections::BTreeMap::new();
    for drive in drives {
        assert_eq!(Split::of(drive), None, "{drive}");
        for (count, index) in
            (2..=8u8).flat_map(|count| (0..count).map(move |index| (count, index)))
        {
            let split = Split::new(count, index).unwrap();
            let name = split.name(drive).unwrap();
            assert_eq!(name.len(), 20, "{name}");
            assert!(is_volume(&name), "{name}");
            assert_eq!(Split::of(&name), Some((drive, split)), "{name}");
            let earlier = seen.insert(name.clone(), (drive, count, index));
            assert_eq!(earlier, None, "{name} names two ranges");
        }
    }
    assert_eq!(seen.len(), 140);
    let first = Split::new(2, 0).unwrap();
    for drive in [
        "vol-0",
        "vol-0123456789abc",
        "vol-0123456789abcdef",
        "vol-0123456789abcd20",
    ] {
        assert_eq!(first.name(drive), None, "{drive}");
    }
}

/// EC2 names a volume by 8 or 17 hexadecimal digits. Each length is drawn a thousand times over all sixteen digits and a
/// thousand times over 0 to 9 alone, of which 35 in 100 end in a count and an index below it.
#[test]
fn no_name_of_the_length_that_ec2_gives_reads_as_a_range() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut drawn = |digits: &[u8]| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        char::from(digits[(state >> 32) as usize % digits.len()])
    };
    for length in [8, 17] {
        for digits in ["0123456789abcdef", "0123456789"] {
            let named = |_| {
                format!(
                    "vol-{}",
                    (0..length)
                        .map(|_| drawn(digits.as_bytes()))
                        .collect::<String>()
                )
            };
            let names: Vec<String> = (0..1_000).map(named).collect();
            assert!(
                names.iter().all(|name| is_volume(name)),
                "{length} {digits}"
            );
            let ranges: Vec<_> = names
                .iter()
                .filter(|name| Split::of(name).is_some())
                .collect();
            assert!(ranges.is_empty(), "{} of 1,000: {ranges:?}", ranges.len());
        }
    }
}

#[test]
fn a_drive_that_leaves_a_range_no_whole_gib_gives_it_no_place() {
    let last = Split::new(2, 1).unwrap();
    assert_eq!(last.span((2 << 30) - 1), None);
    assert_eq!(last.span(0), None);
    assert_eq!(last.span(2 << 30), Some((1 << 30, 1 << 30)));
    assert_eq!(last.span((4 << 30) - 1), Some((1 << 30, 1 << 30)));
    let quarter = (1 << 62) - (1 << 30);
    let fourth = Split::new(4, 3).unwrap();
    assert_eq!(fourth.span(u64::MAX), Some((3 * quarter, quarter)));
}
