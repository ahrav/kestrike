use super::late_us;

#[test]
fn the_standstill_bound_holds_two_deadlines_of_each_client_a_tick_reads_through() {
    const TICK_US: u64 = 1_000_000;
    for service in [kestrike_aws::EC2, kestrike_aws::DYNAMODB] {
        let deadline_us = u64::try_from(service.deadline.as_micros()).unwrap();
        let name = service.name;
        assert!(late_us(TICK_US) >= 2 * deadline_us + TICK_US, "{name}");
    }
}
