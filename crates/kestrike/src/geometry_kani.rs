//! Kani controls of the proofs in `net::geometry`. Each harness runs the
//! production function with one input changed, or its span count with the
//! reciprocal rounded down, and each cover is the negation of an assertion
//! of the proof there, so a cover that is met shows that the proof refuses
//! the planted form.
//!
//! Bounds: the chunk length is one constant a harness, 2048 or 4096 bytes,
//! and the span of the reciprocal's control is three units, the shortest
//! that is no power of two. Every other input is symbolic over the domain
//! of its proof.

#[cfg(kani)]
mod verification {
    use crate::net::{
        FRAGMENT_LEN, FragmentGeometry, GeometryError, GeometryInputs, GeometryRefusal,
    };

    const UNIT: u32 = 4096;
    const FRAGMENT: u64 = FRAGMENT_LEN as u64;

    /// `chunk` with every other input symbolic.
    fn inputs(chunk: u32) -> GeometryInputs {
        GeometryInputs {
            record_chunk_len: chunk,
            response_buffer_len: kani::any(),
            device_max_transfer: kani::any(),
            header_max: kani::any(),
        }
    }

    /// A count that drops the transfer's remainder ends below `total`, and
    /// a last fragment that is not cut at `total` ends past it.
    #[kani::proof]
    fn each_planted_fragment_rule_leaves_the_transfer_untiled() {
        let total: u64 = kani::any();
        let whole = FragmentGeometry::fragments(total - total % FRAGMENT);
        kani::cover!(u128::from(whole) * u128::from(FRAGMENT) < u128::from(total));
        let index: u32 = kani::any();
        kani::assume(u64::from(index) < FragmentGeometry::fragments(total));
        let uncut = FragmentGeometry::fragment(index, u64::MAX);
        kani::cover!(uncut.end > total);
    }

    /// A constructor whose unit is 2048 bytes admits a chunk length off the
    /// 4096 multiple. The control doubles the input ahead of the production
    /// check, which then sees 4096 bytes; no check of 2048 bytes runs.
    #[kani::proof]
    fn a_planted_unit_of_2048_bytes_admits_a_chunk_length_the_proof_refuses() {
        let given = inputs(UNIT / 2);
        let halved = FragmentGeometry::new(GeometryInputs {
            record_chunk_len: 2 * given.record_chunk_len,
            ..given
        });
        kani::cover!(halved.is_ok() && given.record_chunk_len % UNIT != 0);
    }

    /// A constructor that reads the response buffer one byte short reports
    /// a span a whole chunk below the limit, and one that reads the largest
    /// header one byte short admits a span the header fills.
    #[kani::proof]
    fn each_planted_reading_of_the_limits_breaks_the_admission_rule() {
        let given = inputs(UNIT);
        let limit = given.response_buffer_len.min(given.device_max_transfer);
        let short_buffer = FragmentGeometry::new(GeometryInputs {
            response_buffer_len: given.response_buffer_len.saturating_sub(1),
            ..given
        });
        kani::cover!(matches!(
            short_buffer,
            Err(GeometryError { reason: GeometryRefusal::SpanBelowFragment { span }, .. })
                if limit - span >= UNIT
        ));
        let short_header = FragmentGeometry::new(GeometryInputs {
            header_max: given.header_max.saturating_sub(1),
            ..given
        });
        kani::cover!(short_header.is_ok_and(|geometry| given.header_max >= geometry.span()));
    }

    /// The reciprocal `2^72 / 3` rounded down gives another span count than
    /// `bytes / span`, at a byte count where the production one gives it.
    /// `buffers` subtracts the first command's span from an offset before it
    /// divides, so the offset is `span + bytes` and the production count and
    /// the planted one divide the same bytes.
    #[kani::proof]
    fn a_planted_reciprocal_rounded_down_differs_from_the_quotient() {
        let span = 3 * UNIT;
        let geometry = FragmentGeometry::new(GeometryInputs {
            record_chunk_len: UNIT,
            response_buffer_len: span,
            device_max_transfer: span,
            header_max: 0,
        });
        assert!(geometry.is_ok());
        let geometry = geometry.unwrap_or_else(|_| unreachable!("asserted admitted"));
        let bytes: u64 = kani::any();
        kani::assume(bytes < 1 << 24);
        let offset = u64::from(span) + bytes;
        let quotient = geometry.buffers(0, offset..offset + 1).start - 1;
        assert_eq!(quotient, bytes / u64::from(span));
        assert_eq!(
            geometry.buffers(0, bytes..bytes + 1),
            quotient..quotient + 1
        );
        let rounded_down = (u128::from(bytes >> 12) * ((1 << 72) / 3)) >> 72;
        kani::cover!(rounded_down != u128::from(quotient));
    }
}
