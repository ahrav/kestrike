use super::*;

#[test]
fn a_stat_record_names_a_running_child_by_its_parent_and_state() {
    let record = |name: &str, state: &str, parent: u32| {
        format!("4242 ({name}) {state} {parent} 4242 4242 0 -1 4194304 100\n").into_bytes()
    };
    assert_eq!(running_child(&record("fio", "S", 7), 7), Some(true));
    assert_eq!(running_child(&record("fio", "R", 7), 7), Some(true));
    assert_eq!(running_child(&record("fio", "D", 7), 7), Some(true));
    assert_eq!(running_child(&record("fio", "Z", 7), 7), Some(false));
    assert_eq!(running_child(&record("fio", "X", 7), 7), Some(false));
    assert_eq!(running_child(&record("fio", "S", 8), 7), Some(false));
    assert_eq!(running_child(&record("a) S 7 (b", "S", 8), 7), Some(false));
    assert_eq!(running_child(&record("a) Z 8 (b", "R", 7), 7), Some(true));
}

#[test]
fn a_malformed_stat_record_reads_as_unknown() {
    for record in [
        &b""[..],
        b"4242 (fio",
        b"4242 (fio)",
        b"4242 (fio) S",
        b"4242 (fio) S seven 1",
        b"4242 (fio) S -1 1",
        b"4242 (fio) S \xff 1",
    ] {
        assert_eq!(running_child(record, 7), None, "{record:?}");
    }
}
