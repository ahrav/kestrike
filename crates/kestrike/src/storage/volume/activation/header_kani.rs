#[cfg(kani)]
mod verification {
    use super::super::{Activation, CRC_AT, RECORD_LEN, SESSION_AT, TAIL_AT, fields};
    use crate::failover::records::VolumeId;
    use crate::net::ownership::{ActivatedEpoch, ShardGeneration};

    fn activation() -> Activation {
        let volume = VolumeId::from_field(&kani::any());
        let generation = ShardGeneration::new(kani::any());
        let epoch = ActivatedEpoch::new(kani::any());
        kani::assume(volume.is_some() && generation.is_some() && epoch.is_some());
        Activation {
            volume: volume.unwrap(),
            generation: generation.unwrap(),
            epoch: epoch.unwrap(),
        }
    }

    fn written(own: &Activation) -> [u8; CRC_AT] {
        let generation = (own.generation.get() as u32).to_le_bytes();
        let epoch = own.epoch.get().to_le_bytes();
        let mut header = [0; CRC_AT];
        header[..8].copy_from_slice(b"IMGCACT1");
        header[8] = 1;
        header[10..32].copy_from_slice(&own.volume.field());
        header[32..36].copy_from_slice(&generation);
        header[36..40].copy_from_slice(&epoch);
        header[40..44].copy_from_slice(&epoch);
        header[44..48].copy_from_slice(&generation);
        header
    }

    fn read_back() -> [u8; RECORD_LEN] {
        let header: [u8; TAIL_AT] = kani::any();
        let mut record = [0; RECORD_LEN];
        record[..TAIL_AT].copy_from_slice(&header);
        record
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn the_header_decodes_to_an_activation_exactly_where_it_is_the_one_written_for_it() {
        let (own, record) = (activation(), read_back());
        let activated = own.generation.get() < u64::from(u32::MAX) && own.epoch.get() > 0;
        let same = record[..CRC_AT] == written(&own);
        let decoded = fields(&record);
        assert!(
            (decoded == Some(own)) == (same && activated),
            "the header decodes to the activation exactly where its bytes are the ones written for it"
        );
        kani::cover!(same && activated, "the step's own header decodes");
        kani::cover!(
            same && !activated,
            "a header of an exhausted generation or of epoch zero decodes to nothing"
        );
        kani::cover!(
            decoded.is_some() && !same,
            "a header of another activation decodes"
        );
    }

    #[kani::proof]
    #[kani::unwind(64)]
    fn a_planted_decoder_that_skips_the_session_word_takes_a_header_the_comparison_refuses() {
        let (own, record) = (activation(), read_back());
        let own_header = written(&own);
        let mut skipped = record;
        skipped[SESSION_AT..CRC_AT].copy_from_slice(&own_header[SESSION_AT..CRC_AT]);
        kani::cover!(
            fields(&skipped) == Some(own) && record[..CRC_AT] != own_header,
            "a planted decoder that skips the session word takes another session's header as the step's own"
        );
    }
}
