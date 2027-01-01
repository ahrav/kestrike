//! What `RECORD` states of the measure beside its spans: the working values that a row was measured under.
//!
//! Invariant AS-RUN: each figure is read from the plan, the constant or the switch that the tenure ran by, and none is
//! written here a second time. There are two exceptions: [`TEST_BUILD`], which holds two constants that the product keeps
//! private, and which a case compares with their source, and [`WATCHED`], which holds the tenure's order in words.

use serde_json::{Value, json};

use super::super::io2::tenure::SHARE_PERCENT;
use super::host_form;
use super::passes::TURN_US;
use super::sizing::{Plan, TIME_CEILING_NS};

use super::tenure::{STORE_DEADLINE_US, VIEW_US};
use crate::net::owner_tests::OWNER;

/// The two constants of the warm load that a test build compiles with values of its own, whatever its install tick: the
/// pairs that a publication worker publishes between two reads of the readiness word, and the base buckets of one
/// publication group as a power of two.
pub(super) const TEST_BUILD: [(&str, u64); 2] = [("PUBLISH_RUN", 4), ("RUN_BITS", 2)];

/// The steps of a serving turn, in their order: the owner's poll with its sends, the watch, the duties' turn and the watch
/// again. A run under another order times another interval, so a record that lacks it is offered for no row.
pub(super) const WATCHED: [&str; 4] = ["poll", "watch", "duties", "watch"];

/// The build whose executable ran the measure.
#[derive(Debug, Clone, Copy)]
pub(super) struct Built<'b> {
    /// The full id of the commit whose files ran.
    pub(super) commit: &'b str,
    /// The entries that a lane of the warm load installs in one tick at most: the third constant of the test build,
    /// which the build's variable sets.
    pub(super) install_run: usize,
}

/// The measure's member of `RECORD`: `spans`, each as [`Spanned::json`](super::span::Spanned::json) gives it, and
/// `working`. `used` is the id of the capture that the owner's report named last, of the captures that the plan holds a
/// checkpoint slot for. It is stated as `last_named_capture`, and it is no count of passes: a pass that started and was
/// not named moves no id, and an id counts no slot that a tree uses a second time. `waits` is the switch by which a poll
/// of a helpers' pool waits for a running job, as the thread read it up
/// to the span's opening, and none where no call of the watch read it.
pub(super) fn record(
    spans: Vec<Value>,
    (plan, used, waits): (&Plan, u32, Option<bool>),
    built: Built<'_>,
) -> Value {
    let [(_, publish_run), (_, run_bits)] = TEST_BUILD;
    let mut put = OWNER.put;
    let [small_puts, peer_small_puts, rest_ns] = host_form::classes(&mut put, plan.small_puts);
    json!({
        "spans": spans,
        "working": {
            "in_flight_share_percent": SHARE_PERCENT,
            "watched": WATCHED,
            "turn_us": TURN_US,
            "view_us": VIEW_US,
            "store_deadline_us": STORE_DEADLINE_US,
            "capture_policy": {
                "time_ceiling_us": TIME_CEILING_NS / 1_000,
                "side_list": plan.layout.entries,
                "paced_unit_us": plan.paced_unit_ns / 1_000,
            },
            "passes_planned": plan.layout.slots,
            "last_named_capture": used,
            "helpers_wait": waits,
            "admission": {
                "small_puts": small_puts,
                "peer_small_puts": peer_small_puts,
                "rest_ns": rest_ns,
            },
            "test_build": {
                "commit": built.commit,
                "install_run": built.install_run,
                "publish_run": publish_run,
                "run_bits": run_bits,
            },
        },
    })
}
