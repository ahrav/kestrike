//! Directed schedules that exercise volume-loss replay outcomes.

use super::{
    acts, covered, created, dueling, failed, fenced, flip, held, issued, op, opened, racing,
    released, spared, typed,
};

#[rustfmt::skip]
pub(super) fn recipes() -> Vec<(&'static str, Vec<String>)> {
    vec![
        ("replay_absentBeforeLoss", [
            op(1, "replacement", 1, 1), op(2, "create", 1, 1), op(0, "release", 1, 1), op(1, "abandon", 1, 1),
        ].concat()),
        ("replay_hostsLost", [
            acts(&["hostLoss(1)", "hostLoss(2)", "impair(1)", "recover(1)"]), op(1, "replacement", 1, 1),
            op(2, "create", 1, 1), op(1, "abandon", 1, 1),
        ].concat()),
        ("replay_startRacesStart", [
            acts(&["lose(1)", r#"begin(1, "replacement", 1)"#, r#"begin(2, "replacement", 1)"#, "request(1)"]),
            acts(&["request(1)", "request(2)", "request(2)", "request(1)"]), acts(&["request(2)"]),
        ].concat()),
        ("replay_latchAndRelease", [
            opened(), op(2, "replacement", 1, 2), acts(&["impair(2)"]), op(2, "replacement", 1, 3),
            op(0, "release", 1, 2), op(0, "release", 1, 1),
        ].concat()),
        ("replay_unknownStart", [
            acts(&["lose(1)"]), op(1, "replacement", 1, 2), acts(&["unknown(1)"]), op(2, "replacement", 1, 2),
        ].concat()),
        ("replay_unknownCreates", [
            opened(), op(1, "create", 1, 2), acts(&["unknown(1)"]), op(2, "create", 1, 2),
            acts(&[r#"call(2, "drop", false)"#]), op(1, "create", 1, 2), acts(&[r#"call(1, "make", false)"#]),
            op(2, "create", 1, 2), acts(&[r#"call(2, "make", false)"#]), op(1, "create", 1, 2),
            acts(&[r#"call(1, "make", true)"#, "unknown(1)"]), op(2, "create", 1, 2),
            acts(&[r#"call(2, "make", true)"#, "request(2)", "request(2)", "request(2)"]),
        ].concat()),
        ("replay_keptRefusal", [
            issued(), op(2, "create", 1, 2),
            acts(&[r#"call(1, "fail", true)"#, "request(1)", r#"call(2, "make", true)"#, "request(2)"]),
        ].concat()),
        ("replay_createLatches", [
            opened(), acts(&["impair(2)"]), op(2, "create", 1, 2), op(1, "create", 1, 1),
        ].concat()),
        ("replay_createdThenPast", [
            created(), op(2, "create", 1, 2), flip(), op(2, "create", 1, 2), op(2, "replacement", 1, 1),
            acts(&["lose(3)"]), op(2, "abandon", 1, 3), op(2, "flip", 1, 1),
        ].concat()),
        ("replay_abandonReplayed", [
            created(), acts(&["lose(3)"]), op(1, "abandon", 1, 4), op(2, "abandon", 1, 5), acts(&["request(1)"]),
        ].concat()),
        ("replay_abandonHeld", [
            created(), acts(&["lose(3)"]), op(1, "abandon", 1, 4), acts(&["impair(2)"]), op(2, "create", 1, 2),
            acts(&["request(1)"]),
        ].concat()),
        ("replay_abandonOpensHeld", [
            created(), acts(&["lose(3)", "impair(2)"]), op(1, "abandon", 1, 7), op(0, "release", 1, 2),
        ].concat()),
        ("replay_fenceRefusesRetire", [
            racing(), acts(&["request(2)"; 5]), acts(&["request(1)"]), acts(&["request(2)"; 3]),
        ].concat()),
        ("replay_abandonNamedSpare", [
            fenced(), op(2, "abandon", 1, 3), acts(&["request(1)"; 2]),
        ].concat()),
        ("replay_duelingFlips", [dueling(), acts(&["request(1)", "request(2)"])].concat()),
        ("replay_flipRefusesHeld", [covered(), op(1, "flip", 1, 3)].concat()),
        ("replay_flipOfRetired", [
            failed(), acts(&["request(1)"]), op(2, "flip", 1, 2), acts(&["request(1)"; 3]),
        ].concat()),
        ("replay_retiredFlipPast", [
            failed(), acts(&["request(1)"]), op(2, "flip", 1, 0), acts(&["request(1)"; 3]), op(1, "create", 1, 3),
            acts(&[r#"call(1, "make", true)"#, "request(1)", "request(1)"]), flip(), acts(&["request(2)"]),
        ].concat()),
        ("replay_spareOfRetired", [
            created(), op(1, "flip", 1, 1), acts(&["lose(3)"]), op(2, "abandon", 1, 4), acts(&["request(1)"]),
        ].concat()),
        ("replay_raiseOverReleased", [
            released(), op(1, "create", 1, 3), acts(&[r#"call(1, "fail", true)"#, "request(1)"]),
        ].concat()),
        ("replay_abandonStale", [
            created(), acts(&["lose(3)"]), op(1, "abandon", 1, 4), acts(&["impair(2)"]), op(2, "create", 1, 2),
            op(0, "release", 1, 2), acts(&["request(1)"]),
        ].concat()),
        ("replay_refusalUnknown", [
            issued(), acts(&[r#"call(1, "fail", false)"#]), op(2, "create", 1, 2),
            acts(&[r#"call(2, "make", false)"#]), op(1, "create", 1, 2),
            acts(&[r#"call(1, "make", true)"#, "request(1)"]),
        ].concat()),
        ("replay_unknownFlips", [
            created(), op(1, "flip", 1, 3), acts(&["unknown(1)"]), op(2, "flip", 1, 5), acts(&["unknown(2)"]),
            op(1, "flip", 1, 6), acts(&["unknown(1)"]), op(2, "flip", 1, 7), acts(&["unknown(2)"]),
        ].concat()),
        ("replay_flipHeldAtRecheck", [
            created(), op(1, "flip", 1, 9), acts(&["impair(2)"]), op(2, "create", 1, 2), acts(&["request(1)"]),
        ].concat()),
        ("replay_rereadFindsRecorded", [
            issued(), op(2, "create", 1, 2),
            acts(&[r#"call(1, "make", true)"#, "request(1)", "request(1)", "lose(3)"]), op(1, "abandon", 1, 4),
            acts(&[r#"call(2, "make", true)"#]), acts(&["request(2)"; 3]), acts(&["request(1)"; 3]),
        ].concat()),
        ("replay_flipPastAtReread", [
            created(), op(1, "flip", 1, 4), op(2, "flip", 1, 9), acts(&["request(1)"]),
        ].concat()),
        ("replay_spareAndFenceRefused", [
            created(), op(1, "flip", 1, 3), op(2, "flip", 1, 3), acts(&["request(1)", "request(2)"]),
            acts(&["request(1)"; 3]), op(2, "flip", 1, 5), acts(&["request(1)", "request(2)"]),
        ].concat()),
        ("replay_shardTwoCreates", [
            created(), acts(&["lose(2)"]), op(2, "replacement", 2, 3), op(0, "release", 2, 2),
            op(2, "create", 2, 3), acts(&[r#"call(2, "make", true)"#, "request(2)", "request(2)"]),
        ].concat()),
        ("replay_issueRefused", [
            opened(), op(1, "create", 1, 2), op(2, "create", 1, 2), acts(&["request(1)", "request(2)"]),
        ].concat()),
        ("replay_holdRefused", [
            opened(), acts(&["impair(2)"]), op(1, "create", 1, 1), op(2, "create", 1, 1),
            acts(&["request(1)", "request(2)"]),
        ].concat()),
        ("replay_latchRefused", [
            opened(), acts(&["impair(2)"]), op(1, "replacement", 1, 2), op(2, "replacement", 1, 2),
            acts(&["request(1)", "request(2)"]),
        ].concat()),
        ("replay_latchUnknown", [
            opened(), acts(&["impair(2)"]), op(2, "replacement", 1, 2), acts(&["unknown(2)"]),
        ].concat()),
        ("replay_raiseRefused", [
            created(), acts(&["lose(3)"]), op(1, "abandon", 1, 6), op(2, "abandon", 1, 4),
            acts(&["request(1)", "request(2)"]),
        ].concat()),
        ("replay_crashedStarts", [
            acts(&["lose(1)", r#"begin(1, "replacement", 1)"#, "crash(1)"]), op(1, "replacement", 1, 1),
            acts(&["crash(1)"]), op(1, "replacement", 1, 2), acts(&["crash(1)"]), op(1, "replacement", 1, 3),
            acts(&["impair(2)"]), op(1, "replacement", 1, 2), acts(&["crash(1)"]), op(1, "replacement", 1, 3),
            acts(&[r#"begin(0, "release", 1)"#, "crash(0)"]), op(0, "release", 1, 1), acts(&["crash(0)"]),
            op(0, "release", 1, 1), acts(&["unknown(0)", r#"begin(1, "create", 1)"#, "crash(1)"]),
            op(1, "create", 1, 1), acts(&["crash(1)"]),
        ].concat()),
        ("replay_crashedCreates", [
            opened(), acts(&["impair(2)"]), op(1, "create", 1, 1), acts(&["crash(1)", "recover(2)"]),
            op(1, "create", 1, 3), acts(&[r#"call(1, "fail", true)"#, "unknown(1)"]),
        ].concat()),
        ("replay_crashedAbandons", [
            created(), acts(&["lose(3)", r#"begin(1, "abandon", 1)"#, "crash(1)"]), op(1, "abandon", 1, 1),
            acts(&["crash(1)"]), op(1, "abandon", 1, 3), acts(&["crash(1)"]), op(1, "abandon", 1, 3),
            acts(&["unknown(1)"]), op(1, "abandon", 1, 2), acts(&["crash(1)"]), op(1, "abandon", 1, 4),
            acts(&["crash(1)"]), op(1, "abandon", 1, 3), acts(&["crash(1)"]),
        ].concat()),
        ("replay_crashedFlips", [
            created(), acts(&[r#"begin(1, "flip", 1)"#, "crash(1)"]), op(1, "flip", 1, 2), acts(&["crash(1)"]),
            op(1, "flip", 1, 3), acts(&["crash(1)"]), op(1, "flip", 1, 4), acts(&["crash(1)"]), op(1, "flip", 1, 3),
            acts(&["crash(1)"]), op(1, "flip", 1, 4), acts(&["crash(1)"]), op(1, "flip", 1, 5), acts(&["crash(1)"]),
            op(1, "flip", 1, 6), acts(&["crash(1)"]), op(1, "flip", 1, 7), acts(&["crash(1)"]), op(1, "flip", 1, 7),
            acts(&["crash(1)"]),
        ].concat()),
        ("replay_impairedRetained", [acts(&["impair(1)"]), op(1, "replacement", 1, 1)].concat()),
        ("replay_releasedNotLatched", [released(), op(1, "replacement", 1, 2)].concat()),
        ("replay_heldStaysWhenIsolated", [
            held(), acts(&["recover(2)"]), op(1, "replacement", 1, 2), op(1, "create", 1, 1),
        ].concat()),
        ("replay_settleKeepsSpare", [
            created(), acts(&["lose(3)"]), op(1, "abandon", 1, 1), op(2, "abandon", 1, 7), op(2, "create", 1, 3),
            acts(&[r#"call(2, "make", true)"#, "request(2)", "request(2)"]), op(2, "flip", 1, 4),
            acts(&["request(1)"; 2]),
        ].concat()),
        ("replay_abandonStaleAfterTwoRaises", [
            created(), acts(&["lose(3)"]), op(1, "abandon", 1, 1), op(2, "abandon", 1, 7), op(2, "create", 1, 3),
            acts(&[r#"call(2, "make", true)"#, "request(2)", "request(2)", "lose(4)"]), op(2, "abandon", 1, 7),
            acts(&["request(1)"; 2]),
        ].concat()),
        ("replay_crashedProvisionRead", [
            issued(), op(2, "create", 1, 2),
            acts(&[r#"call(1, "make", true)"#, "request(1)", r#"call(2, "make", true)"#, "request(2)"]),
            acts(&["crash(2)"]),
        ].concat()),
        ("replay_displaceRefused", [
            created(), op(1, "flip", 1, 8), op(2, "flip", 1, 5),
            acts(&["request(1)", "request(2)", "request(2)", "request(1)"]), acts(&["request(1)"]),
        ].concat()),
        ("replay_typedNamedAndAbsent", [
            issued(), typed("retire", 1, 1, 2), acts(&[r#"call(1, "make", false)"#]), typed("retire", 2, 3, 1),
        ].concat()),
        ("replay_crashedTypedSteps", [
            created(), flip(), acts(&[r#"typed("retire", 2, 3)"#, "crash(0)"]), typed("retire", 2, 3, 1),
            acts(&["crash(0)"]), typed("retire", 1, 1, 2), acts(&["crash(0)"]), typed("retire", 1, 1, 2),
            acts(&["unknown(0)"]), typed("retire", 1, 1, 1), acts(&["crash(0)"]), typed("retire", 1, 1, 2),
            acts(&[r#"typed("flip", 2, 3)"#, "crash(0)"]), typed("flip", 2, 3, 1), acts(&["crash(0)"]),
        ].concat()),
        ("replay_typedFlipBesideSpare", [spared(), typed("flip", 1, 2, 1)].concat()),
        ("replay_typedFlipOverOtherSpare", [
            acts(&["lose(2)"]), op(2, "replacement", 2, 3), op(2, "create", 2, 3),
            acts(&[r#"call(2, "make", true)"#, "request(2)", "request(2)"]), op(2, "flip", 2, 4),
            typed("flip", 2, 1, 1),
        ].concat()),
        ("replay_unknownReceiptWrites", [
            opened(), acts(&["impair(2)"]), op(1, "create", 1, 1), acts(&["unknown(1)"]), op(0, "release", 1, 2),
            acts(&["recover(2)"]), op(1, "create", 1, 3),
            acts(&[r#"call(1, "make", true)"#, "request(1)", "unknown(1)"]), op(2, "create", 1, 2),
            acts(&["lose(3)"]), op(1, "abandon", 1, 6), acts(&["unknown(1)"]),
        ].concat()),
    ]
}
