//! Client memory built more than once over one receive view.
//!
//! [`ValidEndpointConfig::request_table`] charges and allocates a request table on every call, so a caller
//! builds a client's memory again over the receive view one `initialize` gave. The scene and its two controls
//! hold the first obligation: a client takes the object's exact bytes on each of two builds over one receive
//! view, which the control of the bytes answers, and the pool refuses a second build that takes a receive view
//! of its own, which the control of the view answers. The last case holds the second: each table is charged
//! its bytes, or refused with nothing changed.

use crate::storage::owner_fixture::{TestPlatform, arena, storage};
use crate::storage::{BufferArena, EngineBudget, EngineBudgetExceeded, PoolKind};

use super::client::{Client, ClientMemory};
use super::client_namespace::ClientRequest;
use super::fetch::{Outcome, Releases};
use super::link::{Faults, network};
use super::memory::{EndpointConfig, EndpointMemory, ValidEndpointConfig};
use super::owner_tests::{client_config, collect, drive, entries, key, open, payload, pool, start};
use super::packet::{PacketPool, PacketPoolError, test_arena};
use super::requests::RequestTable;

/// A client's shape under the fixtures' session caps: the owner as its one peer, four request slots, and a
/// receive reserve of one batch. Over the 32 receive buffers of the cases' arena, the reserve leaves 24 for
/// the 16 fetch boxes.
const SHAPE: EndpointConfig = EndpointConfig {
    peers: 1,
    request_slots: 4,
    peer_requests: 4,
    receive_reserve: 8,
    batch: 8,
};

/// The scene of the first obligation. `initialize` gives the receive view and the first table, and `second`
/// gives the second table from the validated configuration, the client's arena and the budget of both builds;
/// a `second` that takes a receive view of its own returns the pool's refusal, and the scene fails on it. The
/// owner publishes the object under key 1 and an object of other bytes under key 2, and `asks` names the key
/// each build's client asks for, the first build's and then the second's. On each build a client over the one
/// receive view, release board, shard routes and link opens its session, completes a GET of its key, whose
/// bytes the scene compares with the object's, and is closed and dropped.
fn a_client_completes_a_get_on_each_build(
    second: impl FnOnce(
        &ValidEndpointConfig<ClientRequest>,
        &BufferArena<TestPlatform>,
        &mut EngineBudget,
    ) -> Result<RequestTable<ClientRequest>, PacketPoolError>,
    asks: [u8; 2],
) {
    let (storage, buffers, owner_receive) = (storage(8), arena(8), pool());
    let (object, other) = (payload(30_000, 1), payload(30_000, 2));
    assert_ne!(object, other, "premise: the two objects differ");
    let client_arena = test_arena(32, 16384);
    let valid = SHAPE.validate(client_arena.config(), 0).unwrap();
    let mut budget = EngineBudget::new(1 << 24);
    let EndpointMemory {
        receive, requests, ..
    } = valid
        .initialize(&client_arena, &mut budget)
        .expect("the first build fits its budget");
    let releases = Releases::new(SHAPE.request_slots, &mut budget).expect("a release board");
    let routes = super::client_tests::routes();
    let (end, owner_end, net) = network(64, 8384, 77, [Faults::default(); 2]);
    let published = [
        (key(1), 0, object.as_slice()),
        (key(2), 0, other.as_slice()),
    ];
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &owner_receive,
        &published,
        vec![owner_end],
    );
    let (nets, mut turn) = ([net], 0);
    // One client's life over a build's table and the link end, asking for the object under `asked`; returns
    // the end its close hands back.
    let mut get = |requests, end, build: &str, asked| {
        let memory = ClientMemory {
            receive: &receive,
            releases: &releases,
            requests,
            sources: Box::default(),
            routes: routes.clone(),
        };
        let (keys, charges) = (&entries()[..1], &mut EngineBudget::new(1 << 24));
        let mut client = Client::initialize(client_config(0), memory, end, keys, 1, charges)
            .expect("a client over the build's memory");
        turn = open(&mut client, &mut owner, &control, &nets, turn);
        let id = client
            .get(key(asked), 0, 1 << 20, turn * 100, 30_000_000)
            .expect("the client admits the GET");
        let mut bytes = Vec::new();
        let clients = &mut [&mut client];
        turn = drive(
            clients,
            &mut owner,
            &control,
            &nets,
            turn,
            20_000,
            |clients| {
                collect(clients[0], id, &mut bytes);
                clients[0].outcome(id).is_some()
            },
        );
        assert_eq!(
            client.outcome(id),
            Some(Outcome::Complete),
            "the {build} build's GET completes"
        );
        assert!(
            bytes == object,
            "the {build} build's GET returns the object's exact bytes"
        );
        assert!(client.retire(id), "a decided request retires");
        let (report, end) = client.close(turn * 100);
        assert!(!report.blocked, "the close leaves no CANCEL unsent");
        end
    };

    let end = get(requests, end, "first", asks[0]);
    let rebuilt = second(&valid, &client_arena, &mut budget)
        .unwrap_or_else(|refused| panic!("a second build takes the one-shot path: {refused:?}"));
    get(rebuilt, end, "second", asks[1]);
}

/// A client completes a GET on the memory `initialize` built, is closed and dropped, and a second client
/// completes the same GET on a table from `request_table`, over the same receive view and release board.
#[test]
fn a_client_completes_a_get_on_each_of_two_builds_over_one_receive_view() {
    a_client_completes_a_get_on_each_build(
        |valid, _, budget| Ok(valid.request_table(budget).expect("the second table fits")),
        [1, 1],
    );
}

/// The control of the bytes: the second build is the positive case's, and its client asks for the owner's
/// other object. The build and the GET complete, and the scene's comparison of the second build's bytes with
/// the object's fails.
#[test]
#[should_panic(expected = "the second build's GET returns the object's exact bytes")]
fn negative_control_a_second_build_whose_get_returns_other_bytes_fails_the_comparison() {
    a_client_completes_a_get_on_each_build(
        |valid, _, budget| Ok(valid.request_table(budget).expect("the second table fits")),
        [1, 2],
    );
}

/// The control of the view: the second build takes what the one-shot path takes beside its table, a receive
/// view of the pool. The first build's view lives, so the pool refuses the second `InUse` and the scene's
/// check of its second build fails with that refusal.
#[test]
#[should_panic(expected = "a second build takes the one-shot path: InUse")]
fn negative_control_a_second_build_that_takes_a_receive_view_of_its_own_is_refused() {
    a_client_completes_a_get_on_each_build(
        |valid, arena, budget| {
            PacketPool::new(arena, PoolKind::PacketReceive, SHAPE.receive_reserve)?;
            Ok(valid.request_table(budget).expect("the second table fits"))
        },
        [1, 1],
    );
}

/// The validated charge is the table's `metadata_bytes`; each call raises the budget by exactly that and gives
/// a table of the validated slots, peers and peer share, three distinct counts here; and a call against a
/// budget one byte short is refused with the budget as it was, no table and no allocation.
#[test]
fn each_table_is_charged_its_metadata_bytes_and_a_refused_charge_changes_nothing() {
    let mut shape = SHAPE;
    (shape.peers, shape.peer_requests) = (2, 1);
    let config = *test_arena(32, 16384).config();
    let valid = shape.validate::<ClientRequest>(&config, 0).unwrap();
    let counts = (shape.request_slots, shape.peers, shape.peer_requests);
    let bytes = RequestTable::<ClientRequest>::metadata_bytes(counts.0, counts.1)
        .expect("the table's bytes fit a word");
    assert_eq!(valid.charge(), bytes);
    // Room for two tables, and one byte short of a third.
    let limit = 3 * bytes - 1;
    let mut budget = EngineBudget::new(limit);
    let unbuilt = crate::instrument::allocations();
    for built in 1..=2 {
        let table = valid.request_table(&mut budget).expect("the table fits");
        assert_eq!(budget.used(), built * bytes, "table {built} is charged");
        assert_eq!((table.slots(), table.peers(), table.peer_cap()), counts);
    }
    let (before, allocations) = (budget, crate::instrument::allocations());
    assert!(allocations > unbuilt, "premise: a built table allocates");
    let refused = valid.request_table(&mut budget).err();
    assert_eq!(crate::instrument::allocations(), allocations);
    let exceeded = EngineBudgetExceeded {
        limit,
        used: 2 * bytes,
        requested: bytes,
    };
    assert_eq!(refused, Some(exceeded), "one byte short returns no table");
    assert_eq!(budget, before, "a refused charge leaves the budget");
}
