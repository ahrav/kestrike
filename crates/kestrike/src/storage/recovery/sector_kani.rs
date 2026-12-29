//! Kani proofs of the sealed unit in `sector`: the stamp predicate
//! (SECTOR-IDENTITY) and the layout that `spread`, `gather` and `room` share.
//!
//! For a slice `b` of at most 4,608 bytes, `stamped(b, id)` holds
//! exactly when `b` is 4,096 bytes long and each of its sectors 1 to 7 begins
//! with `id`'s session word and then its sequence word, both little-endian.
//!
//! Take two units stamped with distinct identities, a mask that picks each of
//! the eight sectors from one of them, and the identity of sector 0's donor.
//! `stamped` accepts exactly the two pure landings among the 256 masks.
//!
//! A unit carries 3,984 logical bytes of header and payload around the seven
//! 16-byte tag ranges at `512 * s` for `s` in 1 to 7. `spread` puts logical
//! byte `q` at `q` where `q` is below 512 and at
//! `q + 16 * ((q - 512) / 496 + 1)` from there on, and every such destination
//! lies outside the tag ranges. With any bytes in the tag ranges, `gather`
//! restores bytes 0 to 3,983 and zeroes bytes 3,984 to 4,095. `room(h)` is
//! `3984 - h` for every header length `h` below 512.
//!
//! Bounds of the layout proof: one unit of 4,096 symbolic bytes, read at a
//! symbolic logical index after `spread` and at a symbolic unit index after
//! `gather`. Between the two calls the harness writes 16 symbolic bytes over
//! each tag range, the bytes `stamp` owns. The unwinding bound of 8 stands
//! above the seven iterations of each loop over sectors 1 to 7.

#[cfg(kani)]
mod verification {
    use super::super::sector::{WriteId, gather, room, spread, stamp, stamped};

    const UNIT: usize = 4096;
    const SECTOR: usize = 512;
    const SECTORS: usize = UNIT / SECTOR;
    /// One sector past a unit, so the characterization reaches a longer slice.
    const LONGEST: usize = UNIT + SECTOR;
    const TAG: usize = 16;
    /// The tags of sectors 1 to 7 together.
    const TAGS: usize = 112;
    /// The header and payload bytes a unit carries.
    const LOGICAL: usize = UNIT - TAGS;

    fn word(bytes: &[u8], at: usize) -> u64 {
        let mut raw = [0; 8];
        raw.copy_from_slice(&bytes[at..at + 8]);
        u64::from_le_bytes(raw)
    }

    fn names(bytes: &[u8], sector: usize, id: WriteId) -> bool {
        let at = sector * SECTOR;
        word(bytes, at) == id.session && word(bytes, at + 8) == id.sequence
    }

    fn tagged(bytes: &[u8], id: WriteId) -> bool {
        names(bytes, 1, id)
            && names(bytes, 2, id)
            && names(bytes, 3, id)
            && names(bytes, 4, id)
            && names(bytes, 5, id)
            && names(bytes, 6, id)
            && names(bytes, 7, id)
    }

    fn identity() -> WriteId {
        WriteId {
            session: kani::any(),
            sequence: kani::any(),
        }
    }

    struct Landing {
        one: WriteId,
        other: WriteId,
        mask: u8,
        id: WriteId,
    }

    impl Landing {
        fn of(bytes: &mut [u8; UNIT], donor: &mut [u8; UNIT]) -> Self {
            let one = identity();
            let other = identity();
            stamp(bytes, one);
            stamp(donor, other);
            let mask: u8 = kani::any();
            for sector in 0..SECTORS {
                if mask >> sector & 1 == 1 {
                    let range = sector * SECTOR..(sector + 1) * SECTOR;
                    bytes[range.clone()].copy_from_slice(&donor[range]);
                }
            }
            let id = if mask & 1 == 0 { one } else { other };
            Self {
                one,
                other,
                mask,
                id,
            }
        }

        fn foreign(&self) -> u8 {
            if self.mask & 1 == 0 {
                self.mask
            } else {
                !self.mask
            }
        }

        fn pure(&self) -> bool {
            self.mask == 0x00 || self.mask == 0xff
        }

        fn session_differs(&self) -> bool {
            self.one.session != self.other.session
        }

        fn sequence_differs(&self) -> bool {
            self.one.sequence != self.other.sequence
        }
    }

    fn write_word(
        bytes: &mut [u8; UNIT],
        sectors: core::ops::Range<usize>,
        offset: usize,
        value: u64,
    ) {
        for sector in sectors {
            let at = sector * SECTOR + offset;
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn the_stamp_predicate_admits_a_unit_exactly_when_its_later_sectors_name_the_identity() {
        let bytes: [u8; LONGEST] = kani::any();
        let id = identity();
        let admitted = stamped(&bytes[..UNIT], id);
        let foreign = (1..SECTORS)
            .filter(|&sector| !names(&bytes, sector, id))
            .count();
        kani::cover!(admitted);
        kani::cover!(!admitted && foreign == 1);
        kani::cover!(!admitted && foreign == SECTORS - 1);
        assert!(
            admitted == tagged(&bytes, id),
            "stamped admits a unit exactly when its later sectors name the identity"
        );
        assert!(
            !stamped(&bytes[..UNIT + 1], id) && !stamped(&bytes, id),
            "stamped refuses a slice longer than a unit"
        );
    }

    #[kani::proof]
    #[kani::unwind(1)]
    fn the_stamp_predicate_refuses_every_slice_of_another_length() {
        let bytes: [u8; LONGEST] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= LONGEST && len != UNIT);
        let id = identity();
        let admitted = stamped(&bytes[..len], id);
        kani::cover!(!admitted && len == 0);
        kani::cover!(
            !admitted && len == LONGEST && tagged(&bytes, id) && names(&bytes, SECTORS, id)
        );
        kani::cover!(!admitted && len == UNIT - SECTOR && tagged(&bytes, id));
        kani::cover!(!admitted && len == UNIT - 1 && tagged(&bytes, id));
        kani::cover!(!admitted && len == UNIT + 1 && tagged(&bytes, id));
        assert!(!admitted, "stamped refuses every slice of another length");
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn of_the_landings_of_two_stamped_writes_only_the_two_pure_landings_are_admitted() {
        let mut bytes: [u8; UNIT] = kani::any();
        let mut donor: [u8; UNIT] = kani::any();
        let landing = Landing::of(&mut bytes, &mut donor);
        let admitted = stamped(&bytes, landing.id);
        let distinct = landing.session_differs() || landing.sequence_differs();
        kani::cover!(admitted && distinct && landing.mask == 0x00);
        kani::cover!(admitted && distinct && landing.mask == 0xff);
        kani::cover!(
            !admitted
                && landing.foreign() == 0x02
                && landing.session_differs()
                && !landing.sequence_differs()
        );
        kani::cover!(
            !admitted
                && landing.foreign() == 0x80
                && !landing.session_differs()
                && landing.sequence_differs()
        );
        assert!(
            admitted == tagged(&bytes, landing.id),
            "a landing is admitted exactly when its later sectors name its identity"
        );
        assert!(!landing.pure() || admitted, "a pure landing is admitted");
        assert!(
            !distinct || admitted == landing.pure(),
            "of two distinct identities only a pure landing is admitted"
        );
    }

    #[kani::proof]
    #[kani::unwind(17)]
    fn each_planted_reading_of_the_stamp_predicate_admits_a_landing_the_reference_refuses() {
        let mut bytes: [u8; UNIT] = kani::any();
        let mut donor: [u8; UNIT] = kani::any();
        let landing = Landing::of(&mut bytes, &mut donor);
        let id = landing.id;
        let expected = tagged(&bytes, id);
        let plant: u8 = kani::any();
        match plant {
            0 => {
                write_word(&mut bytes, 1..2, 0, id.session);
                write_word(&mut bytes, 1..2, 8, id.sequence);
            }
            1 => {
                write_word(&mut bytes, 7..8, 0, id.session);
                write_word(&mut bytes, 7..8, 8, id.sequence);
            }
            2 => write_word(&mut bytes, 1..SECTORS, 8, id.sequence),
            _ => write_word(&mut bytes, 1..SECTORS, 0, id.session),
        }
        let admitted = stamped(&bytes, id);
        kani::cover!(plant == 0 && admitted && !expected && landing.foreign() == 0x02);
        kani::cover!(plant == 1 && admitted && !expected && landing.foreign() == 0x80);
        kani::cover!(plant == 2 && admitted && !expected && !landing.session_differs());
        kani::cover!(plant == 3 && admitted && !expected && !landing.sequence_differs());
    }

    /// Where the unit's layout puts logical byte `q`: sector 0 holds bytes 0
    /// to 511, and each later sector holds the next 496 after its tag.
    fn destination(q: usize) -> usize {
        if q < SECTOR {
            q
        } else {
            q + TAG * ((q - SECTOR) / (SECTOR - TAG) + 1)
        }
    }

    fn in_tag(at: usize) -> bool {
        (1..SECTORS).any(|sector| (sector * SECTOR..sector * SECTOR + TAG).contains(&at))
    }

    #[kani::proof]
    #[kani::unwind(9)]
    fn the_stamp_writes_the_identity_into_the_seven_tags_and_keeps_every_other_byte() {
        let before: [u8; UNIT] = kani::any();
        let id = identity();
        let mut unit = before;
        stamp(&mut unit, id);
        let at: usize = kani::any();
        kani::assume(at < UNIT);
        kani::cover!(at == 0);
        kani::cover!(at == SECTOR + TAG);
        kani::cover!(at == UNIT - 1);
        kani::cover!(in_tag(at) && unit[at] != before[at]);
        assert!(
            in_tag(at) || unit[at] == before[at],
            "stamp keeps every byte outside the seven tags"
        );
        assert!(
            tagged(&unit, id),
            "stamp writes the identity's two words into each tag"
        );
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn a_planted_stamp_over_sector_0_changes_a_byte_outside_the_tags() {
        let before: [u8; UNIT] = kani::any();
        let id = identity();
        let mut unit = before;
        stamp(&mut unit, id);
        write_word(&mut unit, 0..1, 0, id.session);
        write_word(&mut unit, 0..1, 8, id.sequence);
        let at: usize = kani::any();
        kani::assume(at < UNIT);
        kani::cover!(!in_tag(at) && unit[at] != before[at] && tagged(&unit, id));
    }

    #[kani::proof]
    #[kani::unwind(8)]
    fn spread_moves_each_logical_byte_outside_the_tags_and_gather_restores_it_and_zeroes_the_tail()
    {
        let logical: [u8; UNIT] = kani::any();
        let mut unit = logical;
        spread(&mut unit);
        let q: usize = kani::any();
        kani::assume(q < LOGICAL);
        let to = destination(q);
        assert!(!in_tag(to), "no logical byte's destination lies in a tag");
        assert!(
            unit[to] == logical[q],
            "spread puts each logical byte at its destination"
        );
        let tags: [u8; TAGS] = kani::any();
        for sector in 1..SECTORS {
            unit[sector * SECTOR..sector * SECTOR + TAG]
                .copy_from_slice(&tags[(sector - 1) * TAG..sector * TAG]);
        }
        let i: usize = kani::any();
        kani::assume(i < UNIT);
        let held = unit[i];
        let tagged = in_tag(i);
        assert!(
            tagged == (SECTOR <= i && i % SECTOR < TAG),
            "the tag ranges are the first 16 bytes of sectors 1 to 7"
        );
        assert!(
            !tagged || held == tags[(i / SECTOR - 1) * TAG + i % SECTOR],
            "the harness writes every byte of each tag range"
        );
        gather(&mut unit);
        let want = if i < LOGICAL { logical[i] } else { 0 };
        let header: usize = kani::any();
        kani::assume(header < SECTOR);
        kani::cover!(q < SECTOR && to == q);
        kani::cover!(q == SECTOR && to == SECTOR + TAG);
        kani::cover!(q == LOGICAL - 1 && to == UNIT - 1);
        kani::cover!(tagged && held != logical[i]);
        kani::cover!(i >= LOGICAL && held != 0);
        kani::cover!(header == 0);
        kani::cover!(header == SECTOR - 1);
        assert!(
            unit[i] == want,
            "gather restores each logical byte and zeroes the tail"
        );
        assert!(
            room(header) == LOGICAL - header,
            "room is the logical bytes after the header"
        );
    }
}
