//! Witnesses for wrong volume-field and reservation-key codecs. The symbolic proofs retain their own reference rules.

use crate::failover::identity::{Field, IdentityError, Key, MAX_VOLUME_LEN, is_volume_field};

/// Masking the high bit, replacing the last digit, ignoring padding or shortening the length changes a verdict.
#[test]
fn each_planted_volume_check_differs_from_the_grammar() {
    let name = *b"vol-0123456789abcdef0";
    assert!(is_volume_field(21, &name));

    let mut high = name;
    high[4] |= 0x80;
    assert!(!is_volume_field(21, &high));
    assert!(is_volume_field(21, &high.map(|byte| byte & 0x7f)));

    let mut last = name;
    last[20] = b'g';
    assert!(!is_volume_field(21, &last));
    last[20] = b'0';
    assert!(is_volume_field(21, &last));

    let mut padding = [0; MAX_VOLUME_LEN];
    padding[..5].copy_from_slice(b"vol-a");
    padding[5] = b'f';
    assert!(!is_volume_field(5, &padding));
    padding[5] = 0;
    assert!(is_volume_field(5, &padding));

    assert!(!is_volume_field(20, &name));
}

/// Exchanging the two halves changes the refusal, encoding and order. Replacing zero by one admits a key.
#[test]
fn each_planted_key_codec_breaks_its_field_rule() {
    let no_epoch = 1_u64;
    let no_incarnation = 1_u64 << 32;
    assert_eq!(
        Key::decode(no_epoch),
        Err(IdentityError::Zero(Field::Epoch))
    );
    assert_eq!(
        Key::decode(no_incarnation),
        Err(IdentityError::Zero(Field::Incarnation))
    );
    assert_eq!(
        Key::decode(no_epoch.rotate_left(32)),
        Err(IdentityError::Zero(Field::Incarnation))
    );

    let (low, high) = (0x0000_0001_0000_0002_u64, 0x0000_0002_0000_0001_u64);
    assert!(Key::decode(low).unwrap() < Key::decode(high).unwrap());
    let swapped = Key::decode(low.rotate_left(32)).unwrap();
    let second = Key::decode(high.rotate_left(32)).unwrap();
    assert_eq!(swapped.encode(), high);
    assert!(swapped > second);
    assert!(Key::decode(no_incarnation | 1).is_ok());
}
