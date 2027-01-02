//! The Quint family `binder`: the cases of `quint/binder.qnt`, their input texts and argv, and the two
//! replay traces the family declares.
//!
//! Each case's `binder.qnt` is the model with each mutation applied to its one target. Its `case.qnt` imports
//! the model with the case's settings applied in [`CONSTANTS`] declaration order and adds the case's
//! definitions. A case with a recipe gains the action `recipe`, which advances `turn` and takes, at each turn,
//! the one branch whose turn set holds that turn; its verify command steps under `recipe`. Dispatch requires a
//! nonempty invariant name for `Command::Tlc`. The replay binds the committed traces under
//! `crates/kestrike/src/bind/replay_fixtures` to the recipes of [`fixture_recipes`]. The campaign takes each
//! action of [`ACTIONS`] and none of [`BOOT_ACTIONS`].

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::Path;

use super::dispatch::{Family, Module};
use super::{
    Case, CaseFields, Command, DISPATCH, Declaration, Expected, InputTexts, Refusal, Settings,
    Trace, Traces, forms,
};
use crate::fixtures::case::module;
use crate::json::{Object, Value};

#[cfg(test)]
#[path = "binder_tests.rs"]
mod tests;

const CONSTANTS: &[(&str, &str)] = &[
    ("LOCK_GAP", "false"),
    ("COOPERATING", "Set((0, 1), (1, 0))"),
];
const FIXTURES: &str = "crates/kestrike/src/bind/replay_fixtures";
const REPLAY_TEST: &str = "bind::replay_tests::generated_traces_replay";
const MODEL: &str = "binder.qnt";

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases: |_| cases(),
    },
    inputs,
    argv,
    binds_traces: Traces::Bound(|_| declaration()),
};

const ACTIONS: [&str; 31] = [
    "bindOwner",
    "bindPreflight",
    "bindDeviceLock",
    "consultRecords",
    "resolveHops",
    "publish",
    "secondCapture",
    "setOverride",
    "unbind",
    "vfioBind",
    "bindReturn",
    "crash",
    "liveOwnerRefusal",
    "releaseOwner",
    "readRecord",
    "releaseDeviceLock",
    "releaseConsult",
    "groupGuard",
    "restoreUnbind",
    "restoreOverride",
    "restoreBind",
    "restoreOriginalOverride",
    "networkBatch",
    "unlink",
    "releaseReturn",
    "rollbackUnbind",
    "rollbackOverride",
    "rollbackBind",
    "rollbackOriginalOverride",
    "rollbackNetworkBatch",
    "rollbackReturn",
];

const OUTCOMES: [&str; 14] = [
    "preflight-refused",
    "contention-refused",
    "other-owner-refused",
    "published",
    "second-capture-refused",
    "driver-refused",
    "bound",
    "crash-before-publish",
    "crash-after-publish",
    "fresh-release-refuses-missing",
    "guard-refused",
    "fresh-release-restores",
    "rolled-back",
    "live-owner-refused",
];

/// The actions of a boot's change, in the model's order behind [`ACTIONS`]: the rollback's write of the earlier
/// record's mark, the reboot, and a function that leaves its address.
const BOOT_ACTIONS: [&str; 3] = ["republish", "reboot", "depart"];

/// The outcomes of a release behind a boot's change: the clear of an earlier record, refused and done, and a
/// release that passed a device whose function left its address.
const BOOT_OUTCOMES: [&str; 3] = ["clear-refused", "earlier-cleared", "left-passed"];

type Edit = (&'static str, &'static str);

type Setting = (&'static str, &'static str);

/// A mutant case: its name after `binder-mutant-`, the invariant it must violate, the constant settings
/// it overlays and the model edits it applies, in that order.
type Broken = (
    &'static str,
    &'static str,
    &'static [Setting],
    &'static [Edit],
);

const BROKEN: [Broken; 4] = [
    (
        "lock-gap",
        "OneLiveRecordPerVfioDevice",
        &[("LOCK_GAP", "true")],
        &[],
    ),
    (
        "one-way",
        "OneLiveRecordPerVfioDevice",
        &[("COOPERATING", "Set((0, 1))")],
        &[],
    ),
    (
        "unrecorded-move",
        "RecordBeforeDriverExit",
        &[],
        &[(
            "present: st.present.replaceAt(a, true),\n      records:",
            "present: st.present,\n      records:",
        )],
    ),
    (
        "release-ignores-record",
        "ReleaseRestoresOwnRecordOnly",
        &[],
        &[(
            "requests: st.requests.replaceAt(a, st.records.nth(a))",
            "requests: st.requests.replaceAt(a, DEVICES)",
        )],
    ),
];

/// The mutants of the steps that a boot's change brings: the consultation's judgment of an earlier record and of a
/// record of this boot, the write over the binder's earlier record, the rollback's write of that record's mark
/// again, and the release's pass of a device.
const BOOT_BROKEN: [Broken; 5] = [
    (
        "consult-passes-earlier-record",
        "OneLiveRecordPerVfioDevice",
        &[],
        &[(
            "if (st.earlier.nth(b)) names(b, d)",
            "if (st.earlier.nth(b)) false",
        )],
    ),
    (
        "consult-by-serial-alone",
        "WritesUnderOwnRecordOnly",
        &[],
        &[(
            "else st.present.nth(b) and st.records.nth(b).contains(d)))",
            "else names(b, d)))",
        )],
    ),
    (
        "bind-over-keeps-earlier-mark",
        "RecordBeforeDriverExit",
        &[],
        &[(
            "earlier: st.earlier.replaceAt(a, false),",
            "earlier: st.earlier,",
        )],
    ),
    (
        "rollback-removes-earlier-record",
        "RollbackKeepsEarlierRecord",
        &[],
        &[("st.pc.nth(a) == 49 implies not(st.over.nth(a)),", "true,")],
    ),
    (
        "release-passes-standing-device",
        "RecordBeforeDriverExit",
        &[],
        &[(
            "filter(d => st.earlier.nth(a) or not(left(a, d)))",
            "filter(d => st.earlier.nth(a))",
        )],
    ),
];

/// The witnesses of the three steps that pass a record of an earlier boot: each names its case behind
/// `binder-reach-`, the invariant whose violation is the witness, and the state it reaches.
const BESIDE: [(&str, &str, &str); 3] = [
    (
        "bind-beside-an-earlier-record",
        "neverBindsBesideAnEarlierRecord",
        "st.pc.nth(a) == 14 and b != a and st.earlier.nth(b) and\n      \
         st.requests.nth(a).exists(d => st.records.nth(b).contains(d))",
    ),
    (
        "bind-over-an-earlier-record",
        "neverBindsOverAnEarlierRecord",
        "st.pc.nth(a) == 14 and b == a and st.over.nth(a)",
    ),
    (
        "release-beside-an-earlier-record",
        "neverReleasesBesideAnEarlierRecord",
        "st.pc.nth(a) == 35 and b != a and not(st.earlier.nth(a)) and st.earlier.nth(b) and\n      \
         st.requests.nth(a).exists(d => st.records.nth(b).contains(d))",
    ),
];

const ROLLBACK: &str = concat!(
    "  /// A binder at a rollback write of device `d`, or at the rollback's network commands, moved that device: its\n",
    "  /// bind wrote the device's override. A rollback reaches its record's removal, and its return, only with every\n",
    "  /// device it moved back on its kernel driver with the override as found and, for the ENI, the four network\n",
    "  /// values restored.\n",
    "  val RollbackOnlyMoved = ACTORS.forall(a => and {\n",
    "    DEVICES.forall(d => (st.pc.nth(a) >= 40 + 4 * d and st.pc.nth(a) <= 43 + 4 * d) implies\n",
    "      st.moved.nth(a).contains(d)),\n",
    "    st.pc.nth(a) == 48 implies st.moved.nth(a).contains(1),\n",
    "    Set(49, 50).contains(st.pc.nth(a)) implies and {\n",
    "      st.moved.nth(a).forall(d => st.driver.nth(d) == 0 and st.overrides.nth(d) == 0),\n",
    "      st.moved.nth(a).contains(1) implies st.network % 16 == 15,\n",
    "    },\n",
    "  })\n",
    "  /// Witness: a failed bind that moved both devices reaches its record's removal after its network commands.\n",
    "  val neverRollsBackBoth = ACTORS.forall(a =>\n",
    "    not(st.pc.nth(a) == 49 and st.moved.nth(a) == Set(0, 1) and last.act == \"rollbackNetworkBatch\"))\n",
    "  /// Witness: a failed bind of both devices that moved the controller alone reaches its record's removal.\n",
    "  val neverRollsBackTheControllerAlone = ACTORS.forall(a =>\n",
    "    not(st.pc.nth(a) == 49 and st.moved.nth(a) == Set(0) and st.requests.nth(a) == Set(0, 1)))\n",
);

const UNLINK: &str = concat!(
    "  /// A release is at its record's removal only with every device its raw record names back on its kernel driver\n",
    "  /// with the override as found and, when the record names the ENI, the four network values restored.\n",
    "  val UnlinkOnlyAfterRestores = ACTORS.forall(a => st.pc.nth(a) == 35 implies and {\n",
    "    st.releasedNames.nth(a).forall(d => st.driver.nth(d) == 0 and st.overrides.nth(d) == 0),\n",
    "    st.releasedNames.nth(a).contains(1) implies st.network % 16 == 15,\n",
    "  })\n",
    "  /// Witness: a release that took both group guards, so found both devices on vfio-pci, reaches its record's\n",
    "  /// removal.\n",
    "  val neverUnlinksUnderBothGuards = ACTORS.forall(a =>\n",
    "    not(st.pc.nth(a) == 35 and st.guards.nth(0) == a and st.guards.nth(1) == a))\n",
    "  /// Witness: a release of a record of both devices that took no guard, as after a killed release or a bind\n",
    "  /// killed before its first driver write, reaches its record's removal.\n",
    "  val neverUnlinksWithNothingToUnbind = ACTORS.forall(a =>\n",
    "    not(st.pc.nth(a) == 35 and st.releasedNames.nth(a) == Set(0, 1) and st.guards == [-1, -1]))\n",
);

/// The property of a release at an address whose function left, the two definitions it reads and its witness.
/// The text stands apart from [`UNLINK`], whose cases hold their texts as recorded.
const LEFT: &str = concat!(
    "  /// Whether the function that binder `a`'s record names at address `d` is gone from it, in the property's own\n",
    "  /// words: the record names the address and holds there another serial than the one that stands there. The\n",
    "  /// model's `left`, by which a release chooses its walk, is not read.\n",
    "  def gone(a: int, d: int): bool =\n",
    "    st.records.nth(a).contains(d) and st.recorded.nth(a).nth(d) != st.serial.nth(d)\n",
    "  /// Whether binder `a` is at a restore step of its release at address `d`: one of the four driver and override\n",
    "  /// writes there or, at the ENI's address, the network commands.\n",
    "  def restoresAt(a: int, d: int): bool =\n",
    "    (st.pc.nth(a) >= 26 + 4 * d and st.pc.nth(a) <= 29 + 4 * d) or (d == 1 and st.pc.nth(a) == 34)\n",
    "  /// A release of a record of this boot writes nothing at an address whose function left, at any step up to its\n",
    "  /// return. `releaseWrites` holds each driver and override write of a release, so no pair of the binder there\n",
    "  /// names an address whose function is gone. A binder at its release's network commands has asked for the ENI,\n",
    "  /// and the function is not gone from the ENI's address. A binder at a restore step still has its own record,\n",
    "  /// of this boot, and that record names the address the step restores: no step behind the record's removal\n",
    "  /// restores, the clear of an earlier record restores nothing, and a release of a record of the controller\n",
    "  /// alone runs no network command. A function leaves no address that a call names, so none leaves behind a\n",
    "  /// release's own write at its address.\n",
    "  val ReleaseWritesNothingWhereADeviceLeft = ACTORS.forall(a => and {\n",
    "    not(st.earlier.nth(a)) implies\n",
    "      DEVICES.forall(d => gone(a, d) implies not(st.releaseWrites.contains((a, d)))),\n",
    "    st.pc.nth(a) == 34 implies (st.requests.nth(a).contains(1) and not(gone(a, 1))),\n",
    "    DEVICES.forall(d => restoresAt(a, d) implies\n",
    "      (st.present.nth(a) and not(st.earlier.nth(a)) and st.records.nth(a).contains(d))),\n",
    "  })\n",
    "  /// Witness: a release of a record of this boot that still stands is at its record's removal; the function\n",
    "  /// left one address, which the release did not ask for and where it wrote nothing, and the release wrote the\n",
    "  /// device at the other address.\n",
    "  val neverUnlinksPastALeftDevice = ACTORS.forall(a => DEVICES.forall(d =>\n",
    "    not(st.pc.nth(a) == 35 and st.present.nth(a) and not(st.earlier.nth(a)) and gone(a, d) and\n",
    "      not(st.requests.nth(a).contains(d)) and not(st.releaseWrites.contains((a, d))) and\n",
    "      st.releaseWrites.contains((a, 1 - d)))))\n",
);

const CONTROLLER: u32 = 0;
const ENI: u32 = 1;

/// A case of a property stated beside the model: its name after `binder-`, the property it checks, its
/// expected outcome, the definitions it adds to `case.qnt` and the model edits it applies, in that order.
type Stated = (
    &'static str,
    &'static str,
    Expected,
    &'static str,
    &'static [Edit],
);

const STATED: [Stated; 14] = [
    (
        "rollback-only-moved",
        "RollbackOnlyMoved",
        Expected::Ok,
        ROLLBACK,
        &[],
    ),
    (
        "reach-rollback-of-both",
        "neverRollsBackBoth",
        Expected::Violation,
        ROLLBACK,
        &[],
    ),
    (
        "reach-rollback-of-the-controller-alone",
        "neverRollsBackTheControllerAlone",
        Expected::Violation,
        ROLLBACK,
        &[],
    ),
    (
        "mutant-rollback-follows-request",
        "RollbackOnlyMoved",
        Expected::Violation,
        ROLLBACK,
        &[(
            "if (d == 0 and st.moved.nth(a).contains(1)) restorePc(1, true)",
            "if (d == 0 and st.requests.nth(a).contains(1)) restorePc(1, true)",
        )],
    ),
    (
        "mutant-rollback-skips-network",
        "RollbackOnlyMoved",
        Expected::Violation,
        ROLLBACK,
        &[(
            "else if (st.moved.nth(a).contains(1)) 48 else 49",
            "else 49",
        )],
    ),
    (
        "mutant-rollback-always-runs-network",
        "RollbackOnlyMoved",
        Expected::Violation,
        ROLLBACK,
        &[(
            "else if (st.moved.nth(a).contains(1)) 48 else 49",
            "else 48",
        )],
    ),
    (
        "mutant-rollback-keeps-override",
        "RollbackOnlyMoved",
        Expected::Violation,
        ROLLBACK,
        &[(
            "48 else 49), overrides: st.overrides.replaceAt(d, 0) }",
            "48 else 49) }",
        )],
    ),
    (
        "mutant-rollback-skips-rebind",
        "RollbackOnlyMoved",
        Expected::Violation,
        ROLLBACK,
        &[(
            "43 + 4 * d), driver: st.driver.replaceAt(d, 0) }",
            "43 + 4 * d) }",
        )],
    ),
    (
        "unlink-only-after-restores",
        "UnlinkOnlyAfterRestores",
        Expected::Ok,
        UNLINK,
        &[],
    ),
    (
        "reach-guarded-unlink",
        "neverUnlinksUnderBothGuards",
        Expected::Violation,
        UNLINK,
        &[],
    ),
    (
        "reach-unlink-with-nothing-to-unbind",
        "neverUnlinksWithNothingToUnbind",
        Expected::Violation,
        UNLINK,
        &[],
    ),
    (
        "mutant-release-skips-network",
        "UnlinkOnlyAfterRestores",
        Expected::Violation,
        UNLINK,
        &[(
            "else if (st.requests.nth(a).contains(1)) 34 else 35",
            "else 35",
        )],
    ),
    (
        "mutant-release-keeps-override",
        "UnlinkOnlyAfterRestores",
        Expected::Violation,
        UNLINK,
        &[(
            "overrides: st.overrides.replaceAt(d, 0), releaseWrites: released(a, d) },",
            "releaseWrites: released(a, d) },",
        )],
    ),
    (
        "mutant-release-skips-rebind",
        "UnlinkOnlyAfterRestores",
        Expected::Violation,
        UNLINK,
        &[(
            "29 + 4 * d), driver: st.driver.replaceAt(d, 0), releaseWrites",
            "29 + 4 * d), releaseWrites",
        )],
    ),
];

/// The cases of [`LEFT`], in the form of [`STATED`]: the property, its witness and three mutants, one for each
/// clause of the property. The first release walks to the controller's address though the function left it and
/// writes there what stands there. The second runs its network commands by the names of its raw record, so where
/// the function left the ENI's address. The third, a release that asked for the ENI, stands at its network
/// commands again behind its record's removal.
const LEFT_STATED: [Stated; 5] = [
    (
        "release-writes-nothing-where-a-device-left",
        "ReleaseWritesNothingWhereADeviceLeft",
        Expected::Ok,
        LEFT,
        &[],
    ),
    (
        "reach-unlink-past-a-left-device",
        "neverUnlinksPastALeftDevice",
        Expected::Violation,
        LEFT,
        &[],
    ),
    (
        "mutant-release-walks-where-a-device-left",
        "ReleaseWritesNothingWhereADeviceLeft",
        Expected::Violation,
        LEFT,
        &[(
            "filter(d => st.earlier.nth(a) or not(left(a, d)))",
            "filter(d => st.earlier.nth(a) or d == 0 or not(left(a, d)))",
        )],
    ),
    (
        "mutant-release-runs-network-where-the-eni-left",
        "ReleaseWritesNothingWhereADeviceLeft",
        Expected::Violation,
        LEFT,
        &[(
            "else if (st.requests.nth(a).contains(1)) 34 else 35",
            "else if (st.releasedNames.nth(a).contains(1)) 34 else 35",
        )],
    ),
    (
        "mutant-release-runs-network-behind-its-unlink",
        "ReleaseWritesNothingWhereADeviceLeft",
        Expected::Violation,
        LEFT,
        &[(
            "...at(a, st.pc.nth(a) + 1), present:",
            "...at(a, if (st.pc.nth(a) == 35 and st.requests.nth(a).contains(1)) 34 else st.pc.nth(a) + 1), present:",
        )],
    ),
];

fn act(name: &str, binder: u32) -> Vec<String> {
    vec![format!("{name}({binder})")]
}

fn start(a: u32, devices: &[u32]) -> Vec<String> {
    let named = devices
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let mut steps = vec![
        format!("bindOwner({a}, Set({named}))"),
        format!("bindPreflight({a}, true)"),
    ];
    steps.extend(devices.iter().map(|d| format!("bindDeviceLock({a}, {d})")));
    steps
}

fn head(mut steps: Vec<String>, len: usize) -> Vec<String> {
    steps.truncate(len);
    steps
}

fn publish(a: u32, devices: &[u32]) -> Vec<String> {
    let mut steps = act("consultRecords", a);
    if devices.contains(&ENI) {
        steps.extend(act("resolveHops", a));
    }
    steps.extend(act("publish", a));
    steps
}

/// `moved` returns the first `through` of the four accepted steps that move binder `a`'s device `d` from its
/// kernel driver to `vfio-pci`.
fn moved(a: u32, d: u32, through: usize) -> Vec<String> {
    ["secondCapture", "setOverride", "unbind", "vfioBind"][..through]
        .iter()
        .map(|step| format!("{step}({a}, {d}, true)"))
        .collect()
}

fn bind(a: u32, devices: &[u32]) -> Vec<String> {
    let mut steps = [start(a, devices), publish(a, devices)].concat();
    for &d in devices {
        steps.extend(moved(a, d, 4));
    }
    steps.extend(act("bindReturn", a));
    steps
}

fn read(a: u32, devices: &[u32]) -> Vec<String> {
    let mut steps = [act("releaseOwner", a), act("readRecord", a)].concat();
    steps.extend(
        devices
            .iter()
            .map(|d| format!("releaseDeviceLock({a}, {d})")),
    );
    steps.extend(act("releaseConsult", a));
    steps
}

/// `restore` returns the steps that reattach binder `a`'s device `d` to its kernel driver, starting at index
/// `from` of four. `kind` is `restore` for a release and `rollback` for a rollback.
fn restore(a: u32, d: u32, kind: &str, from: usize) -> Vec<String> {
    ["Unbind", "Override", "Bind", "OriginalOverride"][from..]
        .iter()
        .map(|step| format!("{kind}{step}({a}, {d})"))
        .collect()
}

fn network(a: u32, kind: &str) -> Vec<String> {
    vec![format!("{kind}({a})"); 4]
}

fn guard(a: u32, d: u32) -> Vec<String> {
    vec![format!("groupGuard({a}, {d}, true)")]
}

fn refused(step: &str, a: u32, d: u32) -> Vec<String> {
    vec![format!("{step}({a}, {d}, false)")]
}

/// `campaign` returns the 225 actions of the campaign trace, in order, over binders 0 and 1. The recipe takes
/// every action of [`ACTIONS`].
fn campaign() -> Vec<String> {
    let (a, b, both) = (0, 1, [CONTROLLER, ENI]);
    let release_unmoved = [
        read(a, &both),
        restore(a, CONTROLLER, "restore", 3),
        restore(a, ENI, "restore", 3),
        network(a, "networkBatch"),
        act("unlink", a),
        act("releaseReturn", a),
    ]
    .concat();
    [
        start(a, &[CONTROLLER]),
        act("crash", a),
        act("releaseOwner", a),
        act("readRecord", a),
        head(start(a, &both), 3),
        act("liveOwnerRefusal", a),
        head(start(b, &both), 3),
        vec![format!("bindDeviceLock({a}, {ENI})")],
        publish(a, &both),
        act("crash", a),
        start(b, &both),
        act("consultRecords", b),
        release_unmoved.clone(),
        bind(a, &both),
        read(a, &both),
        guard(a, CONTROLLER),
        guard(a, ENI),
        restore(a, CONTROLLER, "restore", 0),
        restore(a, ENI, "restore", 0),
        act("networkBatch", a),
        act("crash", a),
        release_unmoved,
        start(a, &both),
        publish(a, &both),
        moved(a, CONTROLLER, 4),
        refused("secondCapture", a, ENI),
        restore(a, CONTROLLER, "rollback", 0),
        act("unlink", a),
        act("rollbackReturn", a),
        start(a, &[ENI]),
        publish(a, &[ENI]),
        moved(a, ENI, 3),
        refused("vfioBind", a, ENI),
        restore(a, ENI, "rollback", 1),
        network(a, "rollbackNetworkBatch"),
        act("unlink", a),
        act("rollbackReturn", a),
        bind(b, &[ENI]),
        bind(a, &[CONTROLLER]),
        read(a, &[CONTROLLER]),
        guard(a, CONTROLLER),
        restore(a, CONTROLLER, "restore", 0),
        act("unlink", a),
        act("releaseReturn", a),
        read(b, &[ENI]),
        guard(b, ENI),
        restore(b, ENI, "restore", 0),
        network(b, "networkBatch"),
        act("unlink", b),
        act("releaseReturn", b),
        start(a, &[CONTROLLER]),
        publish(a, &[CONTROLLER]),
        moved(a, CONTROLLER, 3),
        act("crash", a),
        head(start(b, &[CONTROLLER]), 2),
        read(a, &[CONTROLLER]),
        restore(a, CONTROLLER, "restore", 1),
        act("unlink", a),
        act("releaseReturn", a),
        start(a, &both),
        publish(a, &both),
        moved(a, CONTROLLER, 4),
        act("crash", a),
        head(start(b, &[CONTROLLER]), 2),
        start(b, &[ENI]),
        act("crash", b),
        start(b, &[ENI]),
        act("consultRecords", b),
        read(a, &both),
        guard(a, CONTROLLER),
        restore(a, CONTROLLER, "restore", 0),
        restore(a, ENI, "restore", 3),
        network(a, "networkBatch"),
        act("unlink", a),
        act("releaseReturn", a),
    ]
    .concat()
}

/// The recipes of the two traces the replay binds, by trace name, in the order the writer runs them: the
/// campaign, then the lock-gap prefix of seven actions, which ends with binder 1's lock of the controller.
pub(crate) fn fixture_recipes() -> [(&'static str, Vec<String>); 2] {
    let prefix = [
        start(0, &[CONTROLLER]),
        act("consultRecords", 0),
        start(1, &[CONTROLLER]),
    ]
    .concat();
    [("campaign", campaign()), ("lock_gap_prefix", prefix)]
}

fn declaration() -> Result<Declaration, Refusal> {
    let traces = fixture_recipes()
        .into_iter()
        .map(|(name, recipe)| {
            let mut metadata = Object::new();
            let actions = recipe.into_iter().map(|a| Value::String(a.into()));
            metadata.insert("recipe", Value::Array(actions.collect()));
            Trace::new(name, MODEL, metadata)
        })
        .collect::<Result<_, _>>()?;
    Declaration::new(FIXTURES, "binder", traces)
}

fn declared(name: impl Into<String>) -> CaseFields {
    CaseFields {
        family: "binder".into(),
        ..CaseFields::new(format!("binder-{}", name.into()))
    }
}

fn checked(name: String, invariant: &str, expected: Expected, extra: &str) -> CaseFields {
    let mut f = declared(name);
    f.invariant = Some(invariant.into());
    f.expected = expected;
    f.extra = extra.into();
    f
}

fn edits(f: &mut CaseFields, mutations: &[Edit]) {
    f.mutations
        .extend(mutations.iter().map(|&(old, new)| (old.into(), new.into())));
}

fn cases() -> Result<Vec<Case>, Refusal> {
    let mut run = checked("campaign".into(), "safety", Expected::Ok, "");
    run.recipe = campaign();
    let mut replay = declared("replay");
    replay.command = Command::Replay;
    let mut fields = vec![run, replay];
    let unreached = |subject: &str, value: &str| {
        let extra = format!("  val unreached = {subject} != \"{value}\"\n");
        checked(
            format!("reach-{value}"),
            "unreached",
            Expected::Violation,
            &extra,
        )
    };
    fields.extend(ACTIONS.iter().map(|action| unreached("last.act", action)));
    fields.extend(
        OUTCOMES
            .iter()
            .map(|outcome| unreached("st.outcome", outcome)),
    );
    let broken = |(name, invariant, settings, mutations): Broken| {
        let mut f = checked(format!("mutant-{name}"), invariant, Expected::Violation, "");
        for &(k, v) in settings {
            f.settings.insert(k.into(), v.into());
        }
        edits(&mut f, mutations);
        f
    };
    fields.extend(BROKEN.map(broken));
    let stated = |(name, invariant, expected, extra, mutations): Stated| {
        let mut f = checked(name.into(), invariant, expected, extra);
        edits(&mut f, mutations);
        f
    };
    fields.extend(STATED.map(stated));
    fields.extend(BOOT_ACTIONS.iter().map(|a| unreached("last.act", a)));
    fields.extend(BOOT_OUTCOMES.iter().map(|o| unreached("st.outcome", o)));
    fields.extend(BOOT_BROKEN.map(broken));
    for (name, invariant, reached) in BESIDE {
        let extra = format!(
            "  val {invariant} = ACTORS.forall(a => ACTORS.forall(b => not(\n    {reached})))\n"
        );
        let reach = format!("reach-{name}");
        fields.push(checked(reach, invariant, Expected::Violation, &extra));
    }
    fields.extend(LEFT_STATED.map(stated));
    let mut cases = vec![forms::typecheck("binder")?, forms::safety("binder")?];
    for f in fields {
        cases.push(Case::try_from(f)?);
    }
    Ok(cases)
}

fn recipe_action(recipe: &[impl AsRef<str>]) -> String {
    let mut picks: Vec<(&str, Vec<String>)> = Vec::new();
    for (turn, action) in recipe.iter().enumerate() {
        let action = action.as_ref();
        match picks.iter_mut().find(|(known, _)| *known == action) {
            Some((_, turns)) => turns.push(turn.to_string()),
            None => picks.push((action, vec![turn.to_string()])),
        }
    }
    let mut text = String::from("  action recipe = all {\n    turn' = turn + 1,\n    any {\n");
    for (action, turns) in picks {
        writeln!(
            text,
            "      all {{ Set({}).contains(turn), {action} }},",
            turns.join(", ")
        )
        .expect("a String takes every write");
    }
    text.push_str("    }\n  }\n");
    text
}

fn instance(case: &Case) -> Result<String, Refusal> {
    let f = case.fields();
    let mut extra = f.extra.clone();
    if !f.recipe.is_empty() {
        extra.push_str(&recipe_action(&f.recipe));
    }
    Ok(case_module(&DISPATCH.constants(case)?, &extra))
}

fn case_module(constants: &Settings, extra: &str) -> String {
    let bindings = constants
        .entries()
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join(", ");
    module("binderCase", "binder", &bindings, extra)
}

/// The text of `case.qnt` for a trace that follows `recipe` at the model's declared constants.
pub(crate) fn trace_case(recipe: &[&str]) -> String {
    let mut constants = Settings::default();
    for &(k, v) in CONSTANTS {
        constants.insert(k.into(), v.into());
    }
    case_module(&constants, &recipe_action(recipe))
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let model = forms::mutate(case, super::coverage::read(source, MODEL)?)?;
    Ok(vec![
        (MODEL.into(), model),
        ("case.qnt".into(), instance(case)?),
    ])
}

fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    Ok(match f.command {
        Command::Replay => forms::replay_argv(REPLAY_TEST),
        Command::Typecheck => forms::typecheck_argv(quint, MODEL),
        Command::Simulate => {
            return Err(Refusal(format!(
                "{}: a binder case runs no simulation",
                f.name
            )));
        }
        Command::Tlc => {
            let invariant = f
                .invariant
                .as_deref()
                .filter(|invariant| !invariant.is_empty())
                .ok_or_else(|| Refusal(format!("{}: a binder check names an invariant", f.name)))?;
            let step = (!f.recipe.is_empty()).then_some("recipe");
            forms::verify_argv(quint, directory, port, "binderCase", invariant, step)
        }
    })
}
