use super::super::BY_NEED;

struct ByNeed;

impl ByNeed {
    fn set() -> Self {
        BY_NEED.set(true);
        Self
    }
}

impl Drop for ByNeed {
    fn drop(&mut self) {
        BY_NEED.set(false);
    }
}

#[test]
fn a_lost_unit_costs_its_rows_alone_at_a_tenure_that_steps_by_need() {
    let _by_need = ByNeed::set();
    super::a_data_unit_the_device_cannot_read_costs_what_the_same_unit_damaged_costs_and_its_rows_stay_lost_at_later_starts();
}

#[test]
fn an_acknowledged_invalidate_of_a_lost_key_holds_at_a_tenure_that_steps_by_need() {
    let _by_need = ByNeed::set();
    super::a_tenure_stopped_before_its_replacement_leaves_the_slot_named_and_an_acknowledged_invalidate_of_a_lost_key_holds();
}

#[test]
fn no_fill_is_taken_while_the_replacement_is_owed_at_a_tenure_that_steps_by_need() {
    let _by_need = ByNeed::set();
    super::no_start_serves_a_lost_key_s_row_behind_a_fill_of_the_key_and_no_fill_is_taken_while_the_replacement_is_owed();
}

#[test]
fn a_tenure_that_can_start_no_pass_ends_with_a_rerun_at_a_tenure_that_steps_by_need() {
    let _by_need = ByNeed::set();
    super::a_capture_start_refused_for_want_of_a_slot_while_the_replacement_is_owed_ends_the_tenure_with_a_rerun();
}
