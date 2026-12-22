//! A shard route (`ShardRoutes`) Bound to tenure D by one session's READY keeps D under two frames of an earlier
//! tenure C of the same shard: the READY of a session at C, which merges under the table's lock
//! (`ShardRoutes::ready`), and a response of that session, which `ShardRoutes::admit` refuses from the shard's
//! published slot without the lock (KEPT-WITHOUT-LOCK in `client/route.rs`). C lies below D in `(g, a)`, on the
//! deposed host or on D's own host. Each test reads the route's high-water (`ShardRoutes::route`) at each
//! response's receipt, records each response as a GET row with that high-water and its acceptance beside
//! both activations, and `oracle::check_clients` judges the history by the rule "a client's recorded
//! high-water fell", which `oracle::clients` states and raises: it passes while every recorded high-water is
//! D, and a high-water of C after D fails it with that rule.

use std::num::NonZeroU32;

use crate::failover::identity::Exhid;
use crate::failover::route::HighWater;
use crate::oracle::{
    Acceptance, ClientId, History, Hypothesis, KeyId, Obligation, OpId, Outcome, Script,
    Tenure as Tag, Verdict, Violation, check_clients,
};
use crate::storage::EngineBudget;

use super::client::route::{Binder, ShardRoutes};
use super::ownership::{ActivatedEpoch, Shard, ShardGeneration, Tenure};

/// The rule a fallen high-water fails the client judgment with.
const FELL: &str = "a client's recorded high-water fell";
/// The hypothesis the two activations are recorded under.
const EVIDENCE: Hypothesis = Hypothesis("client-route");
const CLIENT: ClientId = ClientId(1);
const KEY: KeyId = KeyId(1);
/// The client's boot nonce, which every session of the client shares.
const BOOT: [u8; 16] = [7; 16];
const DEPOSED_HOST: u8 = 1;
const SUCCESSOR_HOST: u8 = 2;

fn shard() -> Shard {
    Shard::new(3).expect("premise: shard 3 is a shard")
}

fn tenure(g: u64, a: u32, host: u8) -> Tenure {
    Tenure {
        generation: ShardGeneration::new(g).expect("premise: a generation"),
        epoch: ActivatedEpoch::new(a).expect("premise: an activated epoch"),
        host: Exhid::new([host; 16]).expect("premise: a host identifier"),
    }
}

/// The successor's tenure D, which the route is Bound to first.
fn successor() -> Tenure {
    tenure(3, 10, SUCCESSOR_HOST)
}

/// The session of the client with this epoch.
fn session(epoch: u64) -> Option<Binder> {
    Some(Binder::new(BOOT, epoch).expect("premise: a session epoch above zero"))
}

fn routes() -> ShardRoutes {
    let capacity = NonZeroU32::new(4).expect("premise: a capacity above zero");
    ShardRoutes::new(capacity, &mut EngineBudget::new(1 << 20))
        .expect("premise: the budget holds a table of four routes")
}

/// The oracle's tag of a tenure: its `(g, a)`.
fn tag(tenure: Tenure) -> Tag {
    Tag {
        g: tenure.generation.get(),
        a: u64::from(tenure.epoch.get()),
    }
}

/// The `(g, a)` the shard's route holds, in any of its states.
fn high_water(routes: &ShardRoutes) -> Option<Tag> {
    routes.route(shard()).map(|route| Tag {
        g: route.generation().get(),
        a: u64::from(route.epoch().get()),
    })
}

/// One response at its receipt: the tenure of the session it arrived on, whether the route admitted it, and the
/// route's high-water read in the same step, when the admission returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Receipt {
    tenure: Tenure,
    accepted: bool,
    high_water: Option<Tag>,
}

/// Receives one response of the session `binder` names, at `tenure`, through the production admission.
fn receive(routes: &ShardRoutes, tenure: Tenure, binder: Option<Binder>) -> Receipt {
    let accepted = routes.admit(shard(), tenure, || binder);
    Receipt {
        tenure,
        accepted,
        high_water: high_water(routes),
    }
}

/// The history: both activations in `(g, a)` order, then each response as a GET row of the one client, a miss
/// tagged with its session's tenure, with the high-water and the acceptance its receipt recorded. Beside it, the
/// row of each response in receipt order.
fn history(activations: [Tenure; 2], receipts: &[Receipt]) -> (History, Vec<OpId>) {
    let mut script = Script::new();
    for activation in activations {
        script.activate(EVIDENCE, Some(tag(activation)), None);
    }
    let mut rows = Vec::with_capacity(receipts.len());
    for receipt in receipts {
        script.in_tenure(Some(tag(receipt.tenure)));
        script.by_client(Some(CLIENT));
        script.observe_next(Acceptance {
            high_water: receipt.high_water,
            accepted: receipt.accepted,
        });
        rows.push(script.lookup(KEY, Outcome::Missing, None));
        script.by_client(None);
        script.in_tenure(None);
    }
    (script.finish(), rows)
}

/// What one run left: whether each READY bound its session, the route after the successor's READY and at the end,
/// and the three receipts in arrival order.
struct Run {
    successor_ready: bool,
    bound: Option<HighWater>,
    earlier_ready: bool,
    receipts: [Receipt; 3],
    last: Option<HighWater>,
}

/// The scenario. A session's READY binds the shard's route to the successor's tenure D and the session receives a
/// response. Then a second session's READY arrives at `second`, followed by a response of that session, and the
/// first session receives one more response. Every READY merges under the table's lock.
fn run(second: Tenure) -> Run {
    let routes = routes();
    let (first_session, second_session) = (session(1), session(2));
    let successor_ready = routes.ready(shard(), successor(), first_session);
    let bound = routes.route(shard());
    let first = receive(&routes, successor(), first_session);
    let earlier_ready = routes.ready(shard(), second, second_session);
    let stale = receive(&routes, second, second_session);
    let again = receive(&routes, successor(), first_session);
    Run {
        successor_ready,
        bound,
        earlier_ready,
        receipts: [first, stale, again],
        last: routes.route(shard()),
    }
}

#[unit_fixture]
/// The tenures C below D in `(g, a)`: an earlier epoch of D's generation on the deposed host, an earlier
/// generation at a higher epoch, and an earlier epoch on D's own host.
fn earlier_tenures() -> [Tenure; 3] {
    [
        tenure(3, 8, DEPOSED_HOST),
        tenure(2, 12, DEPOSED_HOST),
        tenure(3, 8, SUCCESSOR_HOST),
    ]
}

/// A route Bound to D keeps D under the READY of a session of an earlier tenure C and under that session's
/// response: every response's receipt records high-water D, the earlier tenure's response is refused, and the
/// client judgment passes the history.
#[test]
fn a_ready_and_a_response_of_an_earlier_tenure_leave_the_recorded_high_water_at_the_successor() {
    for earlier in earlier_tenures() {
        let at = (tag(earlier), earlier.host == successor().host);
        let run = run(earlier);
        assert!(
            run.successor_ready,
            "premise: the successor's READY binds its session"
        );
        assert_eq!(
            run.bound,
            Some(HighWater::Bound(successor())),
            "premise: the route is Bound to the successor before the earlier tenure's frames"
        );
        assert!(
            tag(earlier) < tag(successor()),
            "premise: {at:?} lies below the successor"
        );
        let (history, _) = history([earlier, successor()], &run.receipts);
        let judged = check_clients(&history);
        assert_eq!(judged, Ok(()), "{at:?}: {:?}", run.receipts);
        let recorded = run.receipts.map(|receipt| receipt.high_water);
        assert_eq!(
            recorded,
            [Some(tag(successor())); 3],
            "{at:?}: every receipt records D"
        );
        let accepted = run.receipts.map(|receipt| receipt.accepted);
        assert_eq!(
            accepted,
            [true, false, true],
            "{at:?}: only the successor's responses are admitted"
        );
        assert!(
            !run.earlier_ready,
            "{at:?}: the earlier tenure's READY binds nothing"
        );
        assert_eq!(
            run.last,
            Some(HighWater::Bound(successor())),
            "{at:?}: the route ends Bound to D"
        );
    }
}

/// The control without the fault: the second session is one more session of the successor's tenure D. Its READY
/// and its response are admitted, every receipt records D, and the client judgment passes the history.
#[test]
fn a_ready_and_a_response_of_the_held_tenure_are_admitted_at_the_same_high_water() {
    let run = run(successor());
    assert!(
        run.successor_ready,
        "premise: the successor's READY binds its session"
    );
    let earlier = earlier_tenures()[0];
    let (history, _) = history([earlier, successor()], &run.receipts);
    let judged = check_clients(&history);
    assert_eq!(judged, Ok(()), "{:?}", run.receipts);
    let recorded = run.receipts.map(|receipt| receipt.high_water);
    assert_eq!(recorded, [Some(tag(successor())); 3]);
    assert_eq!(run.receipts.map(|receipt| receipt.accepted), [true; 3]);
    assert!(
        run.earlier_ready,
        "a READY at the held tenure binds its session"
    );
    assert_eq!(run.last, Some(HighWater::Bound(successor())));
}

/// The judgment can fail: the receipts of the passing run, with the earlier tenure's response recorded as a
/// route lowered to C would record it (admitted, at high-water C), fail the client judgment with the rule, at
/// that response's row. The same edit of the acceptance alone, at high-water D, fails with the other client rule,
/// so the rule names the fallen high-water and nothing else.
#[test]
fn a_receipt_that_records_the_earlier_tenure_after_the_successor_fails_with_the_rule() {
    let earlier = earlier_tenures()[0];
    let run = run(earlier);
    assert!(
        run.successor_ready,
        "premise: the successor's READY binds its session"
    );
    let mut fallen = run.receipts;
    fallen[1] = Receipt {
        tenure: earlier,
        accepted: true,
        high_water: Some(tag(earlier)),
    };
    let mut below = run.receipts;
    below[1].accepted = true;
    let judged = |receipts: &[Receipt; 3]| {
        let (history, rows) = history([earlier, successor()], receipts);
        (check_clients(&history), rows)
    };
    let failed_at = |op, rule| {
        Err(Verdict::Violation(Violation {
            obligation: Obligation::History,
            op,
            rule,
        }))
    };
    let (recorded, _) = judged(&run.receipts);
    assert_eq!(recorded, Ok(()), "premise: the recorded run passes");
    let (fell, rows) = judged(&fallen);
    assert_eq!(
        fell,
        failed_at(rows[1], FELL),
        "the fallen high-water fails at the second response's row"
    );
    let (accepted_below, rows) = judged(&below);
    assert_eq!(
        accepted_below,
        failed_at(
            rows[1],
            "a client accepted a response tagged below its high-water"
        ),
        "the acceptance below the high-water fails at the second response's row"
    );
}
