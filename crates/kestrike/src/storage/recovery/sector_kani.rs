//! Kani proof of the sealed sector's stamp predicate (SECTOR-IDENTITY in
//! `sector`). For a slice `b` of at most 4,608 bytes, `stamped(b, id)` holds
//! exactly when `b` is 4,096 bytes long and each of its sectors 1 to 7 begins
//! with `id`'s session word and then its sequence word, both little-endian.
//!
//! Take two units stamped with distinct identities, a mask that picks each of
//! the eight sectors from one of them, and the identity of sector 0's donor.
//! `stamped` accepts exactly the two pure landings among the 256 masks.

#[cfg(kani)]
mod verification {
    use super::super::sector::{WriteId, stamp, stamped};

    const UNIT: usize = 4096;
    const SECTOR: usize = 512;
    const SECTORS: usize = UNIT / SECTOR;
    /// One sector past a unit, so the characterization reaches a longer slice.
    const LONGEST: usize = UNIT + SECTOR;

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
        let bytes: [u8; UNIT] = kani::any();
        let id = identity();
        let admitted = stamped(&bytes, id);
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
        kani::assume(plant < 4);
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
}
