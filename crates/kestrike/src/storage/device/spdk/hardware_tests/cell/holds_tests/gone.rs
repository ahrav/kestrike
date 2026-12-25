super::super::binding::head_form! {
use super::*;

#[test]
fn a_device_that_is_gone_behind_an_accepted_write_stands_no_data_sent() {
    let lost = Device::Lost(SimControl::latch_gone_at_accept);
    let ran = ran_over(Some(Instant::DataSent), true, lost);
    assert_eq!(ran.stood.map(|(standing, _)| standing.record), None);
    assert_eq!(ran.replies.last(), Some(&Replied::Error));
    assert_eq!(holds::Record::read(&ran.dir, 1), Ok(None));
}
}
