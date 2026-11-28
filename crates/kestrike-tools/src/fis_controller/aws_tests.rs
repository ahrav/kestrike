use super::reply;
use crate::host_stop::{CallFailed, Delivered, Ended, Interrupted, Record, Signal};
use crate::json::Value;

#[test]
fn a_signal_stored_when_the_child_has_ended_takes_the_place_of_its_result() {
    let failed = || Err(Ended::Failed(CallFailed::no_answer(&[], "timed out")));
    for (armed, stored, ended, want) in [
        (true, true, Ok("null".to_owned()), None),
        (true, true, failed(), None),
        (true, false, Ok("null".to_owned()), Some(Some(Value::Null))),
        (false, true, Ok("null".to_owned()), Some(Some(Value::Null))),
        (false, true, failed(), Some(None)),
        (true, false, failed(), Some(None)),
    ] {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        if armed {
            record.arm();
        }
        if stored {
            delivered.deliver(Signal::Terminate);
        }
        let want = want.ok_or(Interrupted(Signal::Terminate));
        assert_eq!(reply(&mut record, ended), want, "{armed} {stored}");
    }
}
