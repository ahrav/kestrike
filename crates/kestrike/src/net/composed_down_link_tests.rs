//! A GET cut short by a link that went down keeps the fragments the device
//! accepted and nothing after them, and a tenure whose port closed ends as
//! a rerun of the kind `PortClosed`.
//!
//! The composed endpoint is the owner over the burst logic on a mock port, a
//! client across the simulated link, and the simulated disk. The mock port's
//! restart fails, so the recovery that follows an uncertain post proves the
//! stop and leaves the owner's transport at `Link::Down`. From then on the
//! transport refuses every send. The client holds exactly the DATA fragments
//! the device accepted before the stop. The client's GET ends `Incomplete`,
//! the outcome of a request that fails after it handed out bytes. The upload
//! the client had begun ends `Unknown` once its resends run out.
//!
//! The cases of a closed port run the same endpoint. The device asks for a
//! reset, and the recovery leaves the link `Link::Down` where the restart
//! fails behind a proven stop and `Link::Lost` where the stop is unproven.
//! Under either the burst logic returns `DatagramError::Closed` from every
//! receive and send, the bridge carries no datagram to the port, and a GET
//! the client begins ends `Failed` with `OwnerUnavailable` at the end of
//! its retries. Each case reads the exit `host::serve::ended` names for the
//! owner behind the turn that closed the port: `Rerun::PortClosed`, and
//! `Rerun::ControllerEvent` for a volume whose device was lost before the
//! port closed. A tenure whose authority withdrew before its port closed
//! ends `Rerun::PortClosed` too, ahead of each row of a withdrawn
//! authority, and so does a tenure whose planned transfer was submitted on
//! the turn whose poll read the port closed. An owner whose admission is
//! closed makes no receive: a port that closes behind the owner's close
//! sets no flag, and that tenure ends by its transfer's own rows. A
//! receive that reports a
//! failure of its own sets no flag
//! and names no exit: that case turns an owner over one simulated link
//! whose every call toward the owner fails.
//!
//! Each test records what it saw in plain values, ends the fixture, and
//! asserts its premises and its property last, so a failed check of those
//! ends in the test's own result line. The fixture's own checks, and a GET
//! the client cannot begin, end a test ahead of that.

use crate::failover::records::Host;
use crate::failover::serving::{Cause, Event};
use crate::host::serve::ended;
use crate::host::{Exit, Rerun};
use crate::native::Link;
use crate::native::mock::MockPort;
use crate::storage::CacheVersion;
use crate::storage::owner_fixture::{arena, storage};

use super::composed_tests::composed;
use super::fetch::{Decider, Outcome};
use super::frame::Status;
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, network};
use super::oracle_endpoint_tests::turn_both;
use super::owner::Handoff;
use super::owner_tests::{key, payload, pool, start};
use super::upload::{PrepareRefused, UploadOutcome};

/// Turns the client's resends and the GET's timers get to run out against
/// the down link.
const TURNS: u64 = 400_000;

/// What the schedule showed.
struct Seen {
    published: Vec<u8>,
    /// Whether the test armed the partial acceptance after the GET's first
    /// reply burst was sent.
    armed: bool,
    /// Chains the transport kept as uncertain.
    quarantined: u64,
    link: Link,
    /// Chains the pools count with the device after the recovery.
    chains_held: u32,
    /// DATA bytes the client had taken when the recovery was over.
    taken_at_stop: usize,
    /// Whether the client accepted both of the upload's fragments.
    supplied: [bool; 2],
    /// Every DATA byte the client took through the GET's end, in order.
    taken: Vec<u8>,
    get: Option<Outcome>,
    upload: Option<UploadOutcome>,
}

fn partial_get_then_down_link() -> Seen {
    let storage = storage(8);
    let object = payload(2 * 8192, 21);
    // Five fragments.
    let published = payload(40_000, 22);
    let mut c = composed(&storage, &[(key(1), 0, &published)], |port| {
        port.restart_error = Some(libc::EIO);
    });

    // An upload the owner admitted and readied; its fragments come later.
    let upload = c
        .client
        .put(key(5), CacheVersion(0), c.turn * 100, 2_000_000)
        .expect("premise: the client begins an upload");
    let mut prepared = Err(PrepareRefused::Phase);
    for _ in 0..400 {
        c.turn();
        prepared = c.client.prepare(upload, 0, object.len() as u32, 60_000);
        if prepared != Err(PrepareRefused::Phase) {
            break;
        }
    }
    assert_eq!(prepared, Ok(()), "premise: the upload reaches PREPARE");
    // The owner's replies to the upload leave before the GET's are counted.
    c.turns(20);

    // The device keeps what it accepts, takes the GET's first reply burst
    // whole, then one chain of the next burst, reporting the one after it
    // uncertain.
    c.port().cleanup = (0, 0);
    let sent_before = c.owner.transport().report().sent;
    let get = c
        .client
        .get(key(1), 0, 1 << 20, c.turn * 100, 2_000_000)
        .expect("premise: the client begins a GET");
    let mut taken = Vec::new();
    let mut armed = false;
    for _ in 0..60 {
        c.turn();
        if !armed && c.owner.transport().report().sent > sent_before {
            let port = c.port();
            port.accept = 1;
            port.uncertain = true;
            armed = true;
        }
        while let Some(fragment) = c.client.take(get) {
            taken.extend_from_slice(fragment.bytes());
        }
    }
    let quarantined = c.owner.transport().report().quarantined;
    let link = c.owner.transport().link();
    let chains_held = c.chains_held();
    let taken_at_stop = taken.len();

    // The upload has not ended; its fragments now wait on the down link.
    let supplied = [
        c.client.supply(upload, 0, &object[..8192]).is_ok(),
        c.client.supply(upload, 1, &object[8192..]).is_ok(),
    ];
    let mut turns = 0;
    while turns < TURNS
        && (c.client.put_outcome(upload).is_none() || c.client.outcome(get).is_none())
    {
        c.turn();
        turns += 1;
        while let Some(fragment) = c.client.take(get) {
            taken.extend_from_slice(fragment.bytes());
        }
    }
    while let Some(fragment) = c.client.take(get) {
        taken.extend_from_slice(fragment.bytes());
    }
    let seen = Seen {
        published,
        armed,
        quarantined,
        link,
        chains_held,
        taken_at_stop,
        supplied,
        taken,
        get: c.client.outcome(get),
        upload: c.client.put_outcome(upload),
    };
    drop(c);
    drop(storage);
    seen
}

/// A failed restart leaves the link down. When the GET ends, the client has
/// taken exactly the two DATA fragments the device accepted, and their bytes
/// equal the first bytes of the published object. The GET ends `Incomplete`
/// and the upload ends `Unknown`.
#[test]
fn a_get_cut_by_a_down_link_keeps_exactly_the_accepted_fragments() {
    let seen = partial_get_then_down_link();
    let accepted = 2 * FRAGMENT_LEN as usize;

    assert!(seen.armed, "premise: the GET's first reply burst was sent");
    assert_eq!(
        seen.quarantined, 1,
        "premise: one chain of the next burst was reported uncertain"
    );
    assert_eq!(
        seen.link,
        Link::Down,
        "the recovery proved the stop and its restart failed"
    );
    assert_eq!(
        seen.chains_held, 0,
        "premise: the proven stop returned every chain"
    );
    assert_eq!(
        seen.taken_at_stop, accepted,
        "premise: the device accepted DATA 0 with the first burst and DATA 1 of the next"
    );
    assert_eq!(
        seen.supplied,
        [true, true],
        "premise: the upload was ready for its fragments and had not ended"
    );
    assert_eq!(
        seen.taken.len(),
        accepted,
        "through the GET's end the client took the accepted fragments and no later one"
    );
    assert!(
        seen.taken == seen.published[..accepted],
        "the fragments the client took are the published object's first bytes"
    );
    assert!(
        matches!(seen.get, Some(Outcome::Incomplete(_))),
        "a GET that handed out fragments and then failed ends Incomplete: {:?}",
        seen.get
    );
    assert_eq!(
        seen.upload,
        Some(UploadOutcome::Unknown),
        "the upload's resends run out against the down link"
    );
}

/// What a tenure showed whose port closed behind a reset.
struct Closed {
    /// Whether the owner read its volume's device lost before the port
    /// closed.
    lost: bool,
    /// The link behind the turn whose reclaim ran the recovery.
    link: Link,
    /// Whether the owner's receive had returned its transport closed behind
    /// that turn.
    closed: bool,
    /// Whether the owner's admission was still open behind that turn.
    open: bool,
    /// The exit `ended` names for the owner behind that turn.
    exit: Option<Exit>,
    /// How a GET ended that the client began once the port had closed, and
    /// who decided it, for a volume that kept its device.
    get: Option<(Outcome, Decider)>,
}

/// The port asks for a reset on its next service, and the recovery the
/// owner's turn runs leaves the link as `port` scripts it, under the
/// fixture's recovery watch, whose one-minute deadline no mock recovery
/// reaches. With `gone` the disk is gone from before the reset on, and the
/// owner reads the loss from its volume with no read of its own. For a
/// volume that kept its device, a GET the client begins behind the reset
/// runs to its end.
fn closed_behind_a_reset(gone: bool, port: impl FnOnce(&mut MockPort)) -> Closed {
    let storage = storage(8);
    let published = payload(8192, 23);
    let mut c = composed(&storage, &[(key(1), 0, &published)], port);
    if gone {
        c.control.set_gone();
    }
    let lost = c.owner.lost();
    c.port().reset = true;
    c.turn();
    let link = c.owner.transport().link();
    let closed = c.owner.transport_closed();
    let open = c.owner.blockers().is_some_and(|blockers| blockers.open);
    let exit = ended(&c.owner);
    let get = (!gone).then(|| {
        let get = c
            .client
            .get(key(1), 0, 1 << 20, c.turn * 100, 2_000_000)
            .expect("premise: the client begins a GET");
        c.turns_until(TURNS, |c| c.client.outcome(get).is_some());
        c.client
            .terminal(get)
            .map(|terminal| (terminal.outcome, terminal.decided_by))
    });
    let seen = Closed {
        lost,
        link,
        closed,
        open,
        exit,
        get: get.flatten(),
    };
    drop(c);
    drop(storage);
    seen
}

/// A reset whose restart fails leaves the link down behind a proven stop,
/// and the owner holds its volume and answers no client. The turn that
/// closed the port ends the tenure as a rerun of the kind `PortClosed`.
#[test]
fn a_port_that_stays_down_ends_the_tenure() {
    let seen = closed_behind_a_reset(false, |port| port.restart_error = Some(libc::EIO));

    assert!(!seen.lost, "premise: the volume kept its device");
    assert_eq!(
        seen.link,
        Link::Down,
        "premise: the recovery proved the stop and its restart failed"
    );
    assert_eq!(
        seen.get,
        Some((Outcome::Failed(Status::OwnerUnavailable), Decider::Wait)),
        "premise: the owner behind the closed port answers no GET, and the client's own wait ends it"
    );
    assert!(
        seen.open,
        "a closed transport leaves the owner's admission as it was"
    );
    assert_eq!(
        seen.exit,
        Some(Exit::Rerun(Rerun::PortClosed)),
        "the turn that closed the port names the tenure's exit"
    );
}

/// A reset whose stop is unproven leaves the link lost. The transport
/// reports that link closed as it reports a down one, and the turn that
/// closed the port ends the tenure as a rerun of the kind `PortClosed`.
#[test]
fn a_link_left_lost_ends_the_tenure() {
    let seen = closed_behind_a_reset(false, |port| port.proven_stops = 0);

    assert!(!seen.lost, "premise: the volume kept its device");
    assert_eq!(
        seen.link,
        Link::Lost,
        "premise: the recovery's stop was unproven"
    );
    assert_eq!(
        seen.get,
        Some((Outcome::Failed(Status::OwnerUnavailable), Decider::Wait)),
        "premise: the owner behind the closed port answers no GET, and the client's own wait ends it"
    );
    assert!(
        seen.open,
        "a closed transport leaves the owner's admission as it was"
    );
    assert_eq!(
        seen.exit,
        Some(Exit::Rerun(Rerun::PortClosed)),
        "the turn that closed the port names the tenure's exit"
    );
}

/// A volume that lost its device before its port closed ends as the lost
/// device's rerun: the row of the lost device stands ahead of the closed
/// port's.
#[test]
fn a_lost_device_outranks_a_closed_port() {
    let seen = closed_behind_a_reset(true, |port| port.restart_error = Some(libc::EIO));

    assert!(
        seen.lost,
        "premise: the disk was gone and the owner read its volume's device lost"
    );
    assert_eq!(
        seen.link,
        Link::Down,
        "premise: the port closed behind the lost device"
    );
    assert!(
        seen.closed,
        "premise: the owner's receive returned its transport closed"
    );
    assert_eq!(
        seen.exit,
        Some(Exit::Rerun(Rerun::ControllerEvent)),
        "a turn that shows both losses ends as the lost device's rerun"
    );
}

/// A closed port ends a withdrawn tenure too: its row stands ahead of every
/// row of a withdrawn authority. The schedule runs once for each of those
/// rows, by the withdrawal that takes it alone: one that requests the flip
/// parks on its request, one that names a later tenure ends deposed, an
/// unheld one keeps the tenure polling with no exit, and a planned one
/// names `Rerun::Planned`. Behind the turn that closed the port each tenure
/// ends `Rerun::PortClosed`.
#[test]
fn a_closed_port_outranks_a_withdrawn_authority() {
    let causes = [
        Cause::ForceDetach,
        Cause::LaterTenure,
        Cause::Unheld,
        Cause::Planned,
    ];
    let [flip, successor, wait, planned] = causes.map(|cause| {
        let storage = storage(8);
        let mut c = composed(&storage, &[], |port| port.restart_error = Some(libc::EIO));
        c.owner
            .authority_event(Event::Withdraw(cause), c.turn * 100);
        let alone = ended(&c.owner);
        c.port().reset = true;
        c.turn();
        let closed = c.owner.transport_closed();
        let exit = ended(&c.owner);
        drop(c);
        drop(storage);
        (alone, closed, exit)
    });

    assert!(
        matches!(flip.0, Some(Exit::Retire(_))),
        "premise: a withdrawal that requests the flip alone parks on its request: {:?}",
        flip.0
    );
    assert_eq!(
        successor.0,
        Some(Exit::Deposed),
        "premise: a withdrawal that names a later tenure alone ends deposed"
    );
    assert_eq!(
        wait.0, None,
        "premise: an unheld withdrawal alone keeps the tenure polling"
    );
    assert_eq!(
        planned.0,
        Some(Exit::Rerun(Rerun::Planned)),
        "premise: the planned withdrawal alone names its own rerun"
    );
    let rows = [
        ("a flip request", flip),
        ("a later tenure", successor),
        ("a wait", wait),
        ("a planned exit", planned),
    ];
    for (row, (_, closed, exit)) in rows {
        assert!(
            closed,
            "premise: the owner's receive returned its transport closed beside {row}"
        );
        assert_eq!(
            exit,
            Some(Exit::Rerun(Rerun::PortClosed)),
            "a closed port ends a withdrawn tenure ahead of {row}"
        );
    }
}

/// A closed port ends a tenure whose planned transfer is outstanding, where
/// the receive closed in the poll of the turn whose duties submitted the
/// transfer: a serving turn polls the owner ahead of its duties, which
/// withdraw for the planned exit, close the owner and record the handoff.
/// The closed port's row stands ahead of the handoff's rows, which keep a
/// withdrawn tenure polling while its transfer is outstanding.
#[test]
fn a_closed_port_outranks_an_outstanding_transfer() {
    let storage = storage(8);
    let mut c = composed(&storage, &[], |port| port.restart_error = Some(libc::EIO));
    c.port().reset = true;
    c.turn();
    let closed = c.owner.transport_closed();
    let now = c.turn * 100;
    c.owner
        .authority_event(Event::Withdraw(Cause::Planned), now);
    c.owner.close(now);
    let target = Host::new(2).expect("a host number above zero");
    let recorded = c.owner.transfer_submitted(target);
    let handoff = c.owner.transfer();
    let exit = ended(&c.owner);
    drop(c);
    drop(storage);

    assert!(
        closed,
        "premise: the owner's receive returned its transport closed"
    );
    assert!(
        recorded,
        "premise: the closed owner recorded the transfer its duties submitted"
    );
    assert_eq!(
        handoff,
        Some(Handoff::Outstanding { target }),
        "premise: the transfer is outstanding"
    );
    assert_eq!(
        exit,
        Some(Exit::Rerun(Rerun::PortClosed)),
        "a closed port ends the tenure ahead of its outstanding transfer"
    );
}

/// An owner whose admission is closed makes no receive, so a port that
/// closes behind the owner's close sets no flag. The duties of a planned
/// transfer withdraw, close the owner and record the handoff; the port
/// closes on a later turn, and the tenure goes on waiting on its
/// outstanding transfer, whose own rows end it.
#[test]
fn a_port_that_closes_behind_the_owner_s_close_sets_no_flag() {
    let storage = storage(8);
    let mut c = composed(&storage, &[], |port| port.restart_error = Some(libc::EIO));
    let now = c.turn * 100;
    c.owner
        .authority_event(Event::Withdraw(Cause::Planned), now);
    c.owner.close(now);
    let target = Host::new(2).expect("a host number above zero");
    let recorded = c.owner.transfer_submitted(target);
    c.port().reset = true;
    c.turns(8);
    let link = c.owner.transport().link();
    let closed = c.owner.transport_closed();
    let exit = ended(&c.owner);
    drop(c);
    drop(storage);

    assert!(
        recorded,
        "premise: the closed owner recorded the transfer its duties submitted"
    );
    assert_eq!(
        link,
        Link::Down,
        "premise: the port closed behind the owner's close"
    );
    assert!(!closed, "a closed owner makes no receive and sets no flag");
    assert_eq!(
        exit, None,
        "the tenure waits on its outstanding transfer and reads no port"
    );
}

/// The turn names the exit ahead of the teardown, and whatever the teardown
/// can do. The schedule is the one of `net::lost_link_close_tests`: a GET
/// streams while the port withholds its transmit returns, so the device
/// holds the GET's chains, and the port then asks for a reset whose stop
/// is unproven, which leaves the link lost. Behind the turn that closed
/// the port the owner is open, its GET is live, and `ended` names
/// `Rerun::PortClosed`. The owner then closes, as the serving loop's
/// teardown closes it. A lost device returns nothing, so the closed owner
/// stays blocked by that one draining GET: its parts do not come back, and
/// the incarnation does not end on the exit its turn named.
#[test]
fn a_lost_link_names_the_exit_while_its_teardown_stays_blocked() {
    let storage = storage(8);
    let object = payload(40_000, 31);
    let mut c = composed(&storage, &[(key(1), 0, &object)], |port| {
        port.proven_stops = 0
    });
    c.withhold_returns();
    let sent_before = c.owner.transport().report().sent;
    let get = c
        .client
        .get(key(1), 0, 1 << 20, c.turn * 100, 30_000_000)
        .expect("premise: the client begins a GET");
    c.turns_until(200, |c| c.owner.transport().report().sent > sent_before);
    c.turns(40);
    let held_at_fault = c.chains_held();
    c.port().reset = true;
    c.turns_until(200, |c| c.owner.transport().link() != Link::Up);
    let link = c.owner.transport().link();
    let closed = c.owner.transport_closed();
    let serving = c.owner.blockers();
    let exit = ended(&c.owner);
    c.return_within_turn();
    c.turns(40);
    while c.client.take(get).is_some() {}
    let _ = c.owner.close(c.turn * 100);
    c.turns(400);
    let torn_down = c.owner.blockers();
    let held_after_close = c.chains_held();
    drop(c);
    drop(storage);

    assert!(
        held_at_fault > 0,
        "premise: the GET put chains with the device before the reset"
    );
    assert_eq!(
        link,
        Link::Lost,
        "premise: the recovery's stop was unproven"
    );
    assert!(
        closed,
        "premise: the owner's receive returned its transport closed"
    );
    assert!(
        serving.is_some_and(|blockers| blockers.open && blockers.census.active == 1),
        "premise: the owner is open and its GET is live behind the turn that closed the port: {serving:?}"
    );
    assert_eq!(
        exit,
        Some(Exit::Rerun(Rerun::PortClosed)),
        "the turn that closed the port names the exit while a request is live"
    );
    assert_eq!(
        held_after_close, held_at_fault,
        "premise: the lost device returned no chain, before the close or behind it"
    );
    assert!(
        torn_down.is_some_and(|blockers| {
            !blockers.open && (blockers.census.active, blockers.census.draining) == (0, 1)
        }),
        "the closed owner stays blocked by the one draining GET: {torn_down:?}"
    );
}

/// Turns an owner's receive fails with a reported failure.
const FAILING_TURNS: u64 = 1_000;

/// The owner's end of the link `network` builds: its second end.
const OWNER_END: usize = 1;

/// An owner alone on one simulated link whose every call toward the owner
/// fails: no client polls, so each failed call is a receive of the owner's
/// own. Returns the calls that failed, the turns behind which `ended`
/// named an exit, and whether the owner reads its transport closed at the
/// end.
fn receive_failing_each_turn() -> (u64, u64, bool) {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let failing = Faults {
        error: 100,
        ..Faults::default()
    };
    let (_client_end, owner_end, net) = network(64, 8384, 91, [Faults::default(), failing]);
    let (mut owner, control) = start(&storage, &buffers, &receive, &[], vec![owner_end]);
    let mut named = 0;
    for turn in 0..FAILING_TURNS {
        turn_both(&mut [], &mut [(&mut owner, &control)], &[&net], turn);
        named += u64::from(ended(&owner).is_some());
    }
    let failed = net.borrow().report(OWNER_END).errors;
    (failed, named, owner.transport_closed())
}

/// A receive that reports a failure of its own is no closed transport: over
/// a thousand turns of such receives the owner sets no flag and no turn
/// names an exit.
#[test]
fn a_receive_that_fails_otherwise_names_no_exit() {
    let (failed, named, closed) = receive_failing_each_turn();

    assert_eq!(
        failed, FAILING_TURNS,
        "premise: the owner's one receive of each turn failed with a reported failure"
    );
    assert!(!closed, "a reported failure sets no flag");
    assert_eq!(named, 0, "no turn of a failing receive names an exit");
}
