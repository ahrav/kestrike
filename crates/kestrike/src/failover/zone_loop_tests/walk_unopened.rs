use super::actuate::Cell;
use crate::failover::zone_loop::status::ZoneStatus;

fn status_past_the_warm_up_of_a_new_loop(served: bool) -> ZoneStatus {
    let mut cell = Cell::new(6, 1);
    cell.run_until(80, Cell::designated);
    if served {
        cell.bounds = cell.bounds.clone().served();
    }
    cell.restart();
    let mut last = None;
    for _ in 0..40 {
        let (survey, _) = cell.tick();
        assert!(cell.zone.gate().is_none());
        last = Some(survey.status().clone());
    }
    let status = last.expect("a survey");
    assert!(!status.holds.warm_up);
    status
}

#[test]
fn a_loop_whose_controller_never_opened_its_phase_reads_otherwise_than_a_loop_that_has_no_controller()
 {
    let status = status_past_the_warm_up_of_a_new_loop;
    assert_ne!(status(true), status(false));
}
