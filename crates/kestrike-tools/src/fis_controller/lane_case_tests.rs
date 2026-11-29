use std::io;

use super::one_process;

#[test]
fn an_id_that_names_a_group_or_passes_pid_t_is_no_one_process() {
    for id in [0, u32::MAX, 1 << 31] {
        let refused = one_process(id).expect_err("the id is refused");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{id}");
    }
    assert_eq!(one_process(7).ok(), Some(7));
    assert_eq!(one_process(i32::MAX as u32).ok(), Some(i32::MAX));
}
