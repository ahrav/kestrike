#[cfg(kani)]
mod verification {
    use super::super::{CHUNK, RECORD_LEN, TAIL_AT, clear, dirty, zero};

    fn nonzero_tail_byte() -> ([u8; RECORD_LEN], usize) {
        let record: [u8; RECORD_LEN] = kani::any();
        let at: usize = kani::any();
        kani::assume((TAIL_AT..RECORD_LEN).contains(&at));
        kani::assume(record[at] != 0);
        (record, at)
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn the_comparison_sees_a_nonzero_tail_byte_at_every_offset() {
        let (record, at) = nonzero_tail_byte();
        kani::cover!(at == RECORD_LEN - 1, "a nonzero last byte");
        assert!(!clear(&record), "the comparison refuses the tail");
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn the_fold_starts_at_or_ahead_of_every_nonzero_tail_byte() {
        let (record, at) = nonzero_tail_byte();
        kani::cover!(at == RECORD_LEN - 1, "a nonzero last byte");
        let dirty = dirty(&record);
        assert!(dirty <= at, "the fold leaves out no nonzero tail byte");
        assert!(dirty >= TAIL_AT, "the fold starts behind the header");
        assert!(
            dirty == TAIL_AT || dirty.is_multiple_of(CHUNK),
            "the fold starts at the tail or at a chunk"
        );
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn both_tail_scans_pass_a_zero_tail_behind_any_header() {
        let header: [u8; TAIL_AT] = kani::any();
        let mut record = [0; RECORD_LEN];
        record[..TAIL_AT].copy_from_slice(&header);
        kani::cover!(
            record[TAIL_AT - 1] != 0,
            "a nonzero byte directly ahead of the tail"
        );
        assert!(clear(&record), "the comparison passes a zero tail");
        assert!(dirty(&record) == RECORD_LEN, "the fold finds a zero tail");
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn a_planted_scan_that_starts_one_byte_late_passes_a_tail_the_fold_finds_dirty() {
        let record: [u8; RECORD_LEN] = kani::any();
        let late = zero(&record[TAIL_AT + 1..CHUNK]);
        kani::cover!(
            late && dirty(&record) == TAIL_AT,
            "a planted scan that starts one byte late passes the first tail byte"
        );
    }
}
