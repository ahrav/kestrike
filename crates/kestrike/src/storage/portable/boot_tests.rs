use super::boot::{BootIdentity, BootRule, BootStamp, BootWitness, STAMP_LEN, Writers};

pub(crate) const HOST: &str = "i-0123456789abcdef0";
pub(crate) const BOOT: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const OTHER_BOOT: &str = "ffffffff-0000-4000-8000-000000000001";
const G: u64 = 3 << 32;

pub(crate) fn witness(host: &str, boot: &str, marker: u64, offset: (u64, u64)) -> BootWitness {
    BootWitness::new(BootIdentity::new(host, boot).unwrap(), marker, offset).unwrap()
}

pub(crate) fn here() -> BootWitness {
    witness(HOST, BOOT, 7, (100, 200))
}

fn stamp(since: u64) -> BootStamp {
    BootStamp::of(&here(), since)
}

fn writers(rows: &[(u64, Option<BootStamp>)]) -> Writers {
    let mut writers = Writers::default();
    for &(session, stamp) in rows {
        writers.note(session, stamp);
    }
    writers
}

fn restored(rule: &BootRule, sessions: &[u64]) -> Vec<u64> {
    (sessions.iter().copied())
        .filter(|session| rule.restores(*session))
        .collect()
}

#[test]
fn an_identity_takes_a_graphic_host_and_the_kernel_s_boot_text_alone() {
    assert!(BootIdentity::new(HOST, BOOT).is_some());
    assert!(BootIdentity::new(&"h".repeat(32), BOOT).is_some());
    for host in ["", &"h".repeat(33), "i 1", "i-\u{e9}", "i-1\n"] {
        assert_eq!(BootIdentity::new(host, BOOT), None, "host {host:?}");
    }
    let upper = BOOT.to_uppercase();
    let unjoined = BOOT.replace('-', "0");
    for boot in [
        "",
        &BOOT[1..],
        &format!("{BOOT}0"),
        &upper,
        &unjoined,
        "00000000-0000-0000-0000-000000000000",
        "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4g",
    ] {
        assert_eq!(BootIdentity::new(HOST, boot), None, "boot {boot:?}");
    }
    assert_ne!(
        BootIdentity::new(HOST, BOOT),
        BootIdentity::new(HOST, OTHER_BOOT)
    );
}

#[test]
fn a_stamp_decodes_to_what_was_encoded_and_zero_bytes_decode_to_no_stamp() {
    let stamp = stamp(G + 2);
    let bytes = stamp.encode();
    assert_eq!(BootStamp::decode(&bytes, G + 6), Ok(Some(stamp)));
    assert_eq!(BootStamp::decode(&bytes, G + 2), Ok(Some(stamp)));
    assert_eq!(BootStamp::decode(&[0; STAMP_LEN], G + 6), Ok(None));
}

#[test]
fn a_stamp_encodes_to_its_72_literal_bytes_and_is_stored_only_for_a_session_that_decodes_it() {
    let offset = (0x1112_1314_1516_1700, 0x1112_1314_1516_1718);
    let stamp = BootStamp::of(&witness(HOST, BOOT, 0x0102_0304_0506_0708, offset), G + 2);
    let literal: [u8; STAMP_LEN] = [
        b'i', b'-', b'0', b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', b'9', b'a', b'b', b'c',
        b'd', b'e', b'f', b'0', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x0a, 0x1b, 0x2c, 0x3d,
        0x4e, 0x5f, 0x4a, 0x6b, 0x8c, 0x7d, 0x9e, 0x0f, 0x1a, 0x2b, 0x3c, 0x4d, 0x08, 0x07, 0x06,
        0x05, 0x04, 0x03, 0x02, 0x01, 0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12, 0x11, 0x02, 0, 0,
        0, 0x03, 0, 0, 0,
    ];
    assert_eq!(STAMP_LEN, 72);
    assert_eq!(stamp.encode(), literal);
    assert_eq!(BootStamp::decode(&literal, G + 2), Ok(Some(stamp)));
    for writer in [G + 2, G + 4, G + 0xFFFF_FFFE] {
        assert_eq!(stamp.stored(writer), Some(literal), "writer {writer:#x}");
    }
    for writer in [G, (2 << 32) + 4, (4 << 32) + 4, 2] {
        assert_eq!(stamp.stored(writer), None, "writer {writer:#x}");
    }
    for since in [G, G + 1, G + 3] {
        let odd = BootStamp::of(&here(), since);
        assert_eq!(odd.stored(G + 8), None, "since {since:#x}");
    }
}

#[test]
fn a_tenure_stamps_its_own_session_behind_a_rule_that_admits_none_and_the_floor_behind_one_that_admits()
 {
    let chain = writers(&[(G + 2, Some(stamp(G + 2))), (G + 4, Some(stamp(G + 2)))]);
    let admits = BootRule::of(G + 6, Some(&here()), &chain);
    assert_eq!(admits.since(G + 6), G + 2);
    assert_eq!(BootRule::NONE.since(G + 6), G + 6);
    let elsewhere = witness("i-0fedcba9876543210", BOOT, 7, (100, 200));
    let other = BootRule::of(G + 6, Some(&elsewhere), &chain);
    assert_eq!(other, BootRule::NONE);
    assert_eq!(other.since(G + 6), G + 6);
    let below = writers(&[
        (G + 2, Some(stamp(G + 2))),
        (G + 4, Some(stamp(G + 4))),
        (G + 6, Some(stamp(G + 4))),
    ]);
    let restarted = BootRule::of(G + 8, Some(&here()), &below);
    assert!(!restarted.covers(&below));
    assert_eq!(restored(&restarted, &[G + 2, G + 4, G + 6]), [G + 4, G + 6]);
    assert_eq!(restarted.since(G + 8), G + 4);
}

#[test]
fn a_stamp_with_an_identity_or_a_since_outside_its_rules_is_refused() {
    let whole = stamp(G + 4).encode();
    let changed = |at: usize, byte: u8| {
        let mut bytes = whole;
        bytes[at] = byte;
        bytes
    };
    let since = |since: u64| {
        let mut bytes = whole;
        bytes[STAMP_LEN - 8..].copy_from_slice(&since.to_le_bytes());
        bytes
    };
    let mut bootless = whole;
    bootless[32..48].fill(0);
    for (what, bytes) in [
        ("a host that opens with a zero byte", changed(0, 0)),
        (
            "a host byte behind a zero byte",
            changed(HOST.len() + 2, b'x'),
        ),
        ("a host byte outside the graphic set", changed(1, b' ')),
        ("a zero boot", bootless),
        ("a since above its writer", since(G + 8)),
        ("a since of another generation", since((2 << 32) + 2)),
        ("a since of epoch zero", since(G)),
        ("a since of an odd epoch", since(G + 3)),
    ] {
        assert!(BootStamp::decode(&bytes, G + 6).is_err(), "{what}");
    }
}

#[test]
fn a_load_restores_from_the_floor_its_direct_predecessor_stamped() {
    let chain = writers(&[
        (G + 2, Some(stamp(G + 2))),
        (G + 4, Some(stamp(G + 2))),
        (G + 6, Some(stamp(G + 2))),
    ]);
    let rule = BootRule::of(G + 8, Some(&here()), &chain);
    assert!(rule.covers(&chain));
    assert_eq!(
        restored(&rule, &[2, G, G + 2, G + 4, G + 6, G + 8]),
        [2, G, G + 2, G + 4, G + 6],
        "a session at or below the checkpoint's reads as the checkpoint's"
    );
}

#[test]
fn a_load_without_its_direct_predecessor_s_stamp_restores_nothing() {
    let sessions = [G + 2, G + 4, G + 6];
    let gap = writers(&[(G + 2, Some(stamp(G + 2))), (G + 4, Some(stamp(G + 2)))]);
    let unstamped = writers(&[(G + 2, Some(stamp(G + 2))), (G + 6, None)]);
    for (what, chain) in [("a session gap", gap), ("no stamp", unstamped)] {
        let rule = BootRule::of(G + 8, Some(&here()), &chain);
        assert_eq!(restored(&rule, &sessions), [0u64; 0], "{what}");
        assert!(!rule.covers(&chain), "{what}");
    }
}

#[test]
fn a_writer_below_the_floor_is_not_restored() {
    let restarted = writers(&[
        (G + 2, Some(stamp(G + 2))),
        (G + 4, Some(stamp(G + 2))),
        (G + 6, Some(stamp(G + 6))),
    ]);
    let rule = BootRule::of(G + 8, Some(&here()), &restarted);
    assert_eq!(restored(&rule, &[G + 2, G + 4, G + 6]), [G + 6]);
    assert!(!rule.covers(&restarted));
}

#[test]
fn a_writer_from_the_floor_up_with_no_vouching_stamp_or_with_another_since_leaves_the_load_no_rule()
{
    let whole = [
        (G + 2, Some(stamp(G + 2))),
        (G + 4, Some(stamp(G + 2))),
        (G + 6, Some(stamp(G + 2))),
    ];
    let sessions = [G + 2, G + 4, G + 6];
    let rule = BootRule::of(G + 8, Some(&here()), &writers(&whole));
    assert_eq!(restored(&rule, &sessions), sessions);
    let earlier = BootStamp::of(&witness(HOST, BOOT, 7, (0, 50)), G + 2);
    let remarked = BootStamp::of(&witness(HOST, BOOT, 8, (100, 200)), G + 2);
    for (what, middle) in [
        ("no stamp", None),
        ("a stamp from before a suspend", Some(earlier)),
        ("a stamp of another marker", Some(remarked)),
        ("a since above the floor", Some(stamp(G + 4))),
    ] {
        let mut rows = whole;
        rows[1].1 = middle;
        let chain = writers(&rows);
        let rule = BootRule::of(G + 8, Some(&here()), &chain);
        assert_eq!(restored(&rule, &sessions), [0u64; 0], "{what}");
        assert!(!rule.covers(&chain), "{what}");
        assert_eq!(rule.since(G + 8), G + 8, "{what}");
    }
    let lowered = writers(&[
        (G + 2, Some(stamp(G + 2))),
        (G + 4, Some(stamp(G + 2))),
        (G + 6, Some(stamp(G + 4))),
    ]);
    let rule = BootRule::of(G + 8, Some(&here()), &lowered);
    assert_eq!(
        restored(&rule, &sessions),
        [0u64; 0],
        "a since below the floor"
    );
}

#[test]
fn a_tenure_behind_a_load_that_admitted_no_session_stamps_its_own_session_and_a_later_load_restores_nothing_below_it()
 {
    let chain = writers(&[(G + 2, Some(stamp(G + 2))), (G + 4, Some(stamp(G + 2)))]);
    assert_eq!(
        BootRule::of(G + 6, Some(&here()), &chain).since(G + 6),
        G + 2
    );
    let unread = writers(&[(G + 2, None), (G + 4, Some(stamp(G + 2)))]);
    let first = BootRule::of(G + 6, Some(&here()), &unread);
    assert_eq!(restored(&first, &[G + 2, G + 4]), [0u64; 0]);
    let since = first.since(G + 6);
    assert_eq!(since, G + 6);
    let read = writers(&[
        (G + 2, Some(stamp(G + 2))),
        (G + 4, Some(stamp(G + 2))),
        (G + 6, Some(stamp(since))),
    ]);
    let second = BootRule::of(G + 8, Some(&here()), &read);
    assert_eq!(restored(&second, &[G + 2, G + 4, G + 6]), [G + 6]);
}

#[test]
fn a_stamp_vouches_only_on_its_own_host_boot_and_marker_and_ahead_of_a_suspend() {
    let chain = writers(&[(G + 2, Some(stamp(G + 2)))]);
    let at = |now: BootWitness| BootRule::of(G + 4, Some(&now), &chain).restores(G + 2);
    assert!(at(here()));
    assert!(at(witness(HOST, BOOT, 7, (200, 900))));
    assert!(at(witness(HOST, BOOT, 7, (0, 0))));
    for (what, now) in [
        (
            "another host",
            witness("i-0123456789abcdef1", BOOT, 7, (100, 200)),
        ),
        ("another boot", witness(HOST, OTHER_BOOT, 7, (100, 200))),
        ("another marker", witness(HOST, BOOT, 8, (100, 200))),
        ("a suspend", witness(HOST, BOOT, 7, (201, 300))),
    ] {
        assert!(!at(now), "{what}");
    }
}

#[test]
fn two_notes_of_one_session_that_differ_leave_it_no_stamp() {
    let sessions = [G + 2, G + 4];
    for second in [Some(stamp(G + 4)), None] {
        let twice = writers(&[
            (G + 2, Some(stamp(G + 2))),
            (G + 4, Some(stamp(G + 2))),
            (G + 4, second),
        ]);
        let rule = BootRule::of(G + 6, Some(&here()), &twice);
        assert_eq!(restored(&rule, &sessions), [0u64; 0], "{second:?}");
    }
    let equal = writers(&[
        (G + 2, Some(stamp(G + 2))),
        (G + 4, Some(stamp(G + 2))),
        (G + 4, Some(stamp(G + 2))),
    ]);
    let rule = BootRule::of(G + 6, Some(&here()), &equal);
    assert_eq!(restored(&rule, &sessions), sessions);
}

#[test]
fn a_load_with_no_witness_void_writers_or_no_writer_restores_nothing() {
    let chain = writers(&[(G + 2, Some(stamp(G + 2)))]);
    assert!(BootRule::of(G + 4, Some(&here()), &chain).restores(G + 2));
    assert!(!BootRule::of(G + 4, None, &chain).restores(G + 2));
    let mut void = chain;
    void.void();
    assert!(!BootRule::of(G + 4, Some(&here()), &void).restores(G + 2));
    let mut crowded = Writers::default();
    for at in 1..=6 {
        crowded.note(G + 2 * at, Some(stamp(G + 2)));
    }
    assert!(!BootRule::of(G + 14, Some(&here()), &crowded).restores(G + 12));
    let none = Writers::default();
    let rule = BootRule::of(G + 4, Some(&here()), &none);
    assert!(!rule.covers(&none));
    assert_eq!(rule, BootRule::NONE);
    assert!(!BootRule::of(1, Some(&here()), &chain).restores(G + 2));
}
