//! The shard route enforces a client's high-water on each response frame. A client offers every frame of a
//! response to its shard route before its fetch core reads the frame (`Inbox::routed` in `net/client.rs`, which
//! `Client::poll` runs for each response frame its session table admits, through `ShardRoutes::admit`), and the
//! route admits a frame only while it is Bound to exactly the session's tenure.
//! These tests call the route table as a client does: `ShardRoutes::ready` for a READY, `ShardRoutes::reply`
//! for an ownership frame and `ShardRoutes::admit` for a response frame.
//! `routes_refuse_response_frames_and_ready_below_the_high_water` in `net/owner_tenure_tests.rs` checks that
//! `Client::poll` drops a frame the route refuses.
//!
//! Each test starts with a session bound at tenure C awaiting two DATA frames and one COMPLETE frame. In the
//! deposition cases, a second session's READY or a serving holder frame raises the same route to D after the
//! first DATA. The session offers each response frame through `ShardRoutes::admit` with tenure C and its
//! binder. The test records a GET row tagged C that carries the route's high-water after the last frame. The
//! test marks the row accepted only if the route admitted every frame, and records it alongside the
//! activations of C and D. `oracle::check_clients` judges that history by the rule "a client accepted a
//! response tagged below its high-water", which `oracle::clients` states and raises.

use std::num::NonZeroU32;

use super::client::route::{Binder, Receiver, ShardRoutes};
use super::client_route_full_table_tests::serving_reply;
use super::ownership::{ActivatedEpoch, Shard, ShardGeneration, Tenure};
use crate::failover::identity::Exhid;
use crate::failover::route::HighWater;
use crate::oracle::{
    Acceptance, ClientId, History, Hypothesis, KeyId, Label, NoInformation, Obligation, Outcome,
    Recorder, Script, Tenure as Tag, Verdict, check_clients,
};
use crate::storage::EngineBudget;

/// The hypothesis the activations are recorded under.
const EVIDENCE: Hypothesis = Hypothesis("shared-shard-route");
const CLIENT: ClientId = ClientId(1);
/// The one object the GETs read, with its label and lengths.
const KEY: KeyId = KeyId(1);
const LABEL: Label = Label(7);
const METADATA: u32 = 4;
const BODY: u64 = 40;
const RULE: &str = "a client accepted a response tagged below its high-water";
/// The frames of the awaited response: two DATA frames and the COMPLETE.
const FRAMES: u32 = 3;

fn shard() -> Shard {
    Shard::new(3).unwrap()
}

/// The tenure `(g, a)` of host `x`.
fn tenure(g: u64, a: u32, x: u8) -> Tenure {
    Tenure {
        generation: ShardGeneration::new(g).unwrap(),
        epoch: ActivatedEpoch::new(a).unwrap(),
        host: Exhid::new([x; 16]).unwrap(),
    }
}

/// The tenure the first session is bound at.
fn c() -> Tenure {
    tenure(2, 8, 1)
}

/// The oracle's tag of `tenure`.
fn tag(tenure: Tenure) -> Tag {
    Tag {
        g: tenure.generation.get(),
        a: u64::from(tenure.epoch.get()),
    }
}

/// The session of client `nonce` at session epoch `epoch`.
fn session(nonce: u8, epoch: u64) -> Binder {
    Binder::new([nonce; 16], epoch).unwrap()
}

/// The shard's high-water as the route table holds it.
fn high_water(routes: &ShardRoutes) -> Option<Tag> {
    routes.route(shard()).map(|route| Tag {
        g: route.generation().get(),
        a: u64::from(route.epoch().get()),
    })
}

/// One call models route admission for one response frame of `session` at `tenure`.
fn offer(routes: &ShardRoutes, session: Binder, tenure: Tenure) -> bool {
    routes.admit(shard(), tenure, || Some(session))
}

/// The route's answers for one response.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Receipt {
    tenure: Tag,
    /// The route's high-water after the response's last frame.
    high_water: Option<Tag>,
    admitted: u32,
    refused: u32,
    /// True when the route admitted all `FRAMES` frames.
    accepted: bool,
}

/// What raises the shared route between the response's first DATA and its remaining frames.
#[derive(Clone, Copy)]
enum Raise {
    /// The control: the route stays Bound to C.
    None,
    /// The READY of a second session, bound at this tenure.
    Ready(Tenure),
    /// A serving ownership reply from this tenure's host that names the tenure.
    Holder(Tenure),
}

impl Raise {
    fn successor(self) -> Option<Tenure> {
        match self {
            Self::None => None,
            Self::Ready(d) | Self::Holder(d) => Some(d),
        }
    }
}

/// One recorded step of the shard's history.
#[derive(Debug, Clone)]
enum Step {
    Activate(Tag),
    Read(Receipt),
}

/// What one run of the scenario left.
struct Run {
    /// Whether session 1's READY bound the route to C.
    bound: bool,
    /// The route after the raise.
    raised: Option<HighWater>,
    /// The response the session awaited across the raise.
    receipt: Receipt,
    steps: Vec<Step>,
}

/// Session 1's READY binds the route to C. Session 1 offers every response frame against C, even when
/// `Raise::Ready` or `Raise::Holder` advances the shared route after the first DATA frame.
fn run(raise: Raise) -> Run {
    let routes =
        ShardRoutes::new(NonZeroU32::new(4).unwrap(), &mut EngineBudget::new(1 << 20)).unwrap();
    let first = session(1, 1);
    let bound = routes.ready(shard(), c(), Some(first));
    let mut steps = vec![Step::Activate(tag(c()))];

    let mut admitted = u32::from(offer(&routes, first, c()));

    match raise {
        Raise::None => {}
        Raise::Ready(d) => {
            routes.ready(shard(), d, Some(session(2, 1)));
        }
        Raise::Holder(d) => {
            routes.reply(&serving_reply(shard(), d), Receiver::Bound(c()));
        }
    }
    let raised = routes.route(shard());
    steps.extend(raise.successor().map(|d| Step::Activate(tag(d))));

    for _ in 1..FRAMES {
        admitted += u32::from(offer(&routes, first, c()));
    }
    let receipt = Receipt {
        tenure: tag(c()),
        high_water: high_water(&routes),
        admitted,
        refused: FRAMES - admitted,
        accepted: admitted == FRAMES,
    };
    steps.push(Step::Read(receipt.clone()));
    Run {
        bound,
        raised,
        receipt,
        steps,
    }
}

/// The history of `steps`: the first activation's tenure publishes the object, and each GET is a client row
/// tagged with its session's tenure that carries the reported high-water and acceptance. An accepted GET is a
/// hit whose delivery completes with the object's bytes, and a refused GET is a lookup that reports
/// `NoInformation::Refused`.
fn history(steps: &[Step]) -> History {
    let mut script = Script::new();
    let mut published = false;
    for step in steps {
        match step {
            Step::Activate(tenure) => {
                script.activate(EVIDENCE, Some(*tenure), None);
                if !published {
                    script.publish_sized(KEY, LABEL, METADATA, BODY);
                    published = true;
                }
            }
            Step::Read(receipt) => {
                script.in_tenure(Some(receipt.tenure));
                script.by_client(Some(CLIENT));
                script.observe_next(Acceptance {
                    high_water: receipt.high_water,
                    accepted: receipt.accepted,
                });
                if receipt.accepted {
                    let op = script.lookup(KEY, Outcome::Hit, Some(LABEL));
                    let bytes = Recorder::content(KEY, LABEL, METADATA, BODY);
                    let lengths = (METADATA, BODY);
                    script.deliver_sized(op, KEY, LABEL, lengths, Outcome::Complete, bytes);
                } else {
                    let refused = Outcome::NoInformation(NoInformation::Refused);
                    script.lookup(KEY, refused, None);
                }
                script.by_client(None);
                script.in_tenure(None);
            }
        }
    }
    script.finish()
}

#[unit_fixture]
/// Asserts that the run's history passes the client judgment and that the route admitted only the frame offered
/// before `raise`.
fn assert_refused(raise: Raise, raised: HighWater) {
    let d = raise.successor().unwrap();
    assert!(tag(c()) < tag(d), "D succeeds C");
    let run = run(raise);
    assert!(run.bound, "session 1's READY bound the route to C");
    assert_eq!(run.raised, Some(raised), "the raise moved the shared route");
    assert_eq!(
        check_clients(&history(&run.steps)),
        Ok(()),
        "the client's acceptances: {:?}",
        run.receipt
    );
    assert_eq!(
        run.receipt,
        Receipt {
            tenure: tag(c()),
            high_water: Some(tag(d)),
            admitted: 1,
            refused: 2,
            accepted: false,
        },
        "the route admitted the DATA before the raise and refused the last DATA and the COMPLETE"
    );
}

/// A second session's READY binds the shared route to D, a later epoch of C's generation, while session 1
/// awaits the rest of a response at C. The route refuses the remaining frames of C's response. The history
/// records C's response as rejected under high-water D.
#[test]
fn a_deposed_response_is_refused_after_a_second_sessions_ready_raised_the_route() {
    let d = tenure(2, 10, 2);
    assert_refused(Raise::Ready(d), HighWater::Bound(d));
}

/// When D's host names next-generation tenure D in a serving ownership reply, the shared route becomes a
/// Candidate of D. The route refuses the remaining frames of C's response as it does under a Bound D.
#[test]
fn a_deposed_response_is_refused_after_a_holder_frame_named_the_successor() {
    let d = tenure(3, 2, 2);
    assert_refused(Raise::Holder(d), HighWater::Candidate(d));
}

/// With `Raise::None`, admission of all three frames establishes the baseline for the refusal tests.
#[test]
fn a_response_is_accepted_while_the_route_is_bound_to_its_tenure() {
    let run = run(Raise::None);
    assert!(run.bound, "session 1's READY bound the route to C");
    assert_eq!(run.raised, Some(HighWater::Bound(c())));
    assert_eq!(check_clients(&history(&run.steps)), Ok(()));
    assert_eq!(
        run.receipt,
        Receipt {
            tenure: tag(c()),
            high_water: Some(tag(c())),
            admitted: FRAMES,
            refused: 0,
            accepted: true,
        }
    );
}

#[test]
fn the_history_of_an_accepted_deposed_response_fails_the_rule() {
    let mut run = run(Raise::Ready(tenure(2, 10, 2)));
    assert_eq!(check_clients(&history(&run.steps)), Ok(()));
    let Some(Step::Read(receipt)) = run.steps.last_mut() else {
        panic!("the run ends with the awaited GET");
    };
    receipt.accepted = true;
    let verdict = check_clients(&history(&run.steps)).unwrap_err();
    assert_eq!(
        verdict.violated(),
        Some((Obligation::History, RULE)),
        "{verdict:?}"
    );
    assert!(matches!(verdict, Verdict::Violation(_)));
}
