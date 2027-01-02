use super::*;

/// NO-LOSS-FENCE: a detach request that the witness of a displaced instance asks for (`Witness::loss_fence`) is
/// turned down ahead of the provider. The
/// adapter's call is not made, the count of such requests rises, the last call stays as it stood, and the
/// answer is `Unknown`. A request that states another kind makes the adapter's one call and brings each reply
/// back as the adapter gave it. Effects that sent the turned-down request, and effects that answered it
/// `Accepted` or `AlreadyDetached`, which a loop reads as a detach under way or done, fail here. The kernel
/// crate's cells hold `Witness::loss_fence` to each kind of witness a loop hands out; only that crate's test
/// build makes a displaced instance's witness, so this case gives the rule the witness's answer.
#[test]
fn a_loss_fence_s_detach_is_turned_down_ahead_of_the_provider_and_every_other_is_sent() {
    let volume = VolumeId::new("vol-a1").unwrap();
    let instance = InstanceId::new("i-00000002").unwrap();
    let mut effects = Effects::new(Vec::<DetachReply>::new(), ());
    let turned_down = effects.asked(true, (volume, instance), |_| {
        panic!("a loss fence's detach reached the adapter")
    });
    assert_eq!(turned_down, DetachReply::Unknown);
    assert_eq!((effects.fences, effects.calls), (1, 0));
    assert_eq!(effects.last, None);
    let replies = [
        DetachReply::Accepted,
        DetachReply::AlreadyDetached,
        DetachReply::Unknown,
    ];
    for (nth, reply) in replies.into_iter().enumerate() {
        let answered = effects.asked(false, (volume, instance), |sent| {
            sent.push(reply);
            reply
        });
        assert_eq!(answered, reply);
        assert_eq!(effects.attacher.len(), nth + 1);
        let call = "DetachVolume vol-a1 i-00000002".to_owned();
        assert_eq!(effects.last, Some((call, format!("{reply:?}"))));
    }
    assert_eq!((effects.fences, effects.calls), (1, 3));
}
