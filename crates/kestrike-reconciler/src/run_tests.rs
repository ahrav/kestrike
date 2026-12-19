use super::{WALL_STEP_US, wall_step};

fn lead(loop_us: u64, wall_us: u64) -> i128 {
    i128::from(wall_us) - i128::from(loop_us)
}

const TICK_US: u64 = 10_000_000;
const WALL_US: u64 = 1_797_712_684_207_106;

#[test]
fn a_wall_clock_at_the_loop_s_pace_names_no_step() {
    let earlier = lead(0, WALL_US);
    assert_eq!(wall_step(earlier, lead(TICK_US, WALL_US + TICK_US)), None);
}

#[test]
fn a_suspend_that_both_clocks_count_names_no_step() {
    let earlier = lead(7 * TICK_US, WALL_US);
    let slept = 3_600_000_000;
    let later = lead(8 * TICK_US + slept, WALL_US + TICK_US + slept);
    assert_eq!(wall_step(earlier, later), None);
}

#[test]
fn a_wall_clock_set_forward_is_named_with_its_size() {
    let earlier = lead(TICK_US, WALL_US);
    let later = lead(2 * TICK_US, WALL_US + TICK_US + 1_200_000_000);
    assert_eq!(wall_step(earlier, later), Some(1_200_000_000));
}

#[test]
fn a_wall_clock_set_back_is_named_with_its_size() {
    let earlier = lead(TICK_US, WALL_US);
    let later = lead(2 * TICK_US, WALL_US + TICK_US - 86_400_000_000);
    assert_eq!(wall_step(earlier, later), Some(-86_400_000_000));
}

#[test]
fn a_wall_clock_set_back_past_the_epoch_is_named_from_its_zero_reading() {
    let earlier = lead(TICK_US, WALL_US);
    let later = lead(2 * TICK_US, 0);
    let moved = -i128::from(WALL_US) - i128::from(TICK_US);
    assert_eq!(wall_step(earlier, later), Some(moved));
}

#[test]
fn the_bound_is_the_least_movement_named() {
    let earlier = lead(0, WALL_US);
    let below = WALL_STEP_US - 1;
    assert_eq!(
        wall_step(earlier, lead(TICK_US, WALL_US + TICK_US + below)),
        None
    );
    assert_eq!(
        wall_step(earlier, lead(TICK_US, WALL_US + TICK_US - below)),
        None
    );
    assert_eq!(
        wall_step(earlier, lead(TICK_US, WALL_US + TICK_US + WALL_STEP_US)),
        Some(i128::from(WALL_STEP_US))
    );
    assert_eq!(
        wall_step(earlier, lead(TICK_US, WALL_US + TICK_US - WALL_STEP_US)),
        Some(-i128::from(WALL_STEP_US))
    );
}

#[test]
fn a_slew_of_one_part_in_twelve_over_a_default_tick_stays_below_the_bound() {
    let earlier = lead(0, WALL_US);
    let slewed = TICK_US / 12;
    assert!(slewed < WALL_STEP_US);
    assert_eq!(
        wall_step(earlier, lead(TICK_US, WALL_US + TICK_US + slewed)),
        None
    );
}
