use kestrike::failover::records::{CodecError, Namespace, VolumeId};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::Key;

use super::{Undecoded, late_us, table_id};

#[test]
fn the_standstill_bound_holds_two_deadlines_of_each_client_a_tick_reads_through() {
    const TICK_US: u64 = 1_000_000;
    for service in [kestrike_aws::EC2, kestrike_aws::DYNAMODB] {
        let deadline_us = u64::try_from(service.deadline.as_micros()).unwrap();
        let name = service.name;
        assert!(late_us(TICK_US) >= 2 * deadline_us + TICK_US, "{name}");
    }
}

/// Distinct bytes make every byte position observable in `table_id(instance)`, and the low value makes each
/// group's zero padding observable.
#[test]
fn a_store_instance_prints_as_the_table_id_of_its_sixteen_bytes_in_order() {
    let bytes = [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc,
        0xfe,
    ];
    let instance = Namespace::new(bytes).unwrap();
    assert_eq!(table_id(instance), "01234567-89ab-cdef-1032-547698badcfe");
    let low = Namespace::new([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]).unwrap();
    assert_eq!(table_id(low), "00000000-0000-0000-0000-000000000001");
}

#[test]
fn a_line_names_one_record_with_its_command_and_at_most_three_of_several_with_the_count_of_the_rest()
 {
    let volume = |name: &str| Key::Volume(VolumeId::new(name).unwrap());
    let records = [
        (Key::Replacement(Shard::new(3).unwrap()), CodecError::Length),
        (volume("vol-0a"), CodecError::Version),
        (volume("vol-0b"), CodecError::Field),
        (volume("vol-0c"), CodecError::Version),
        (volume("vol-0d"), CodecError::Version),
    ];
    let lines = [1..2, 0..2, 0..3, 0..5].map(|named| Undecoded(&records[named]).to_string());
    let each = "read each with kestrike-record, the first as kestrike-record 'replacement#3'";
    let expected = [
        "looked-up record volume#vol-0a does not decode (Version); read it with kestrike-record 'volume#vol-0a'"
            .to_owned(),
        format!(
            "2 looked-up records do not decode: replacement#3 (Length), volume#vol-0a (Version); {each}"
        ),
        format!(
            "3 looked-up records do not decode: replacement#3 (Length), volume#vol-0a (Version), volume#vol-0b \
             (Field); {each}"
        ),
        format!(
            "5 looked-up records do not decode: replacement#3 (Length), volume#vol-0a (Version), volume#vol-0b \
             (Field) and 2 more; {each}"
        ),
    ];
    assert_eq!(lines, expected);
}
