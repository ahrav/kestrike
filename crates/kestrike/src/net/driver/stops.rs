//! The stops of a turn's offers: behind a get or a put that an endpoint's engine refused for room, the pass offers that engine no later request the same refusal would meet.
//!
//! Invariants owned by this module:
//!
//! - A STOP HOLDS ONLY WHAT THE ENGINE WOULD REFUSE ALIKE. An engine client gives room back where a request retires or a lease of a closed request drops, and a pass of offers does neither: it changes a client through an operation's offer and through the session policy's signal alone. The receive boxes a get reserves are read from the client's configuration and its session's caps, never from the get, and the client checks them ahead of its request table. So behind a get refused for receive boxes every later get of the pass at that endpoint would be refused for them, and behind a get or a put refused for a request slot every later get or put would be refused for one: both pass the one admission of the client's request table, by the session's slot cap, the peer's share, the table's free slots and the wire generations. A put reserves no receive box, so a stop for receive boxes holds no put. Each endpoint has its own client, with its own request table and its own reserved boxes, so one endpoint's stop holds no offer to another. An invalidate takes neither room: no stop holds one and its refusal sets none.
//! - A SIGNAL OR AN UNSENT INVALIDATE LIFTS EVERY STOP. An offer that showed the session policy a signal may have opened or ended a session, and an INVALIDATE the engine left unsent may have ended its session with the requests it held, so behind either the pass offers every waiting request again, at every endpoint.
//!
//! The proof rests on two premises: one thread turns the driver, and no other holder drops a lease of a client inside a turn. One thing outside the driver can still change what an engine answers inside a pass: another holder of the shard routes the clients share, on another thread, can raise a route between two offers. A request a stop holds back then meets the engine's refusal for no route in the next turn that offers it, as it would had the route moved behind the pass.

/// The room of an engine client that a get or a put waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Room {
    /// Receive boxes for a get's initial grant. A put reserves none.
    Receive,
    /// A request slot, which a get and a put take alike.
    Request,
}

/// One endpoint's stops: for each room, the last lift behind which a refusal for that room set its stop.
#[derive(Clone, Copy)]
struct Stop {
    receive: u64,
    request: u64,
}

/// Every endpoint's stops of the pass under way.
pub(super) struct Stops {
    /// The lifts so far. A stop stands while it carries this count, so one lift ends every endpoint's stops at once, and a pass begins with one.
    lifts: u64,
    of: Box<[Stop]>,
}

impl Stops {
    /// No stop at any of `endpoints` endpoints.
    pub(super) fn new(endpoints: usize) -> Self {
        let none = Stop {
            receive: 0,
            request: 0,
        };
        Self {
            lifts: 1,
            of: vec![none; endpoints].into(),
        }
    }

    /// The bytes the stops of `endpoints` endpoints hold on the heap.
    pub(super) fn bytes(endpoints: usize) -> usize {
        endpoints.saturating_mul(size_of::<Stop>())
    }

    /// Lifts every stop of every endpoint.
    pub(super) fn lift(&mut self) {
        self.lifts += 1;
    }

    /// Sets `endpoint`'s stop for `room`, which its engine has just refused a get or a put for.
    pub(super) fn set(&mut self, endpoint: usize, room: Room) {
        let stop = &mut self.of[endpoint];
        match room {
            Room::Receive => stop.receive = self.lifts,
            Room::Request => stop.request = self.lifts,
        }
    }

    /// Whether `endpoint`'s stop for `room` stands: its engine refused a get or a put for `room` in this pass, behind the last lift.
    pub(super) fn stands(&self, endpoint: usize, room: Room) -> bool {
        let stop = self.of[endpoint];
        let set = match room {
            Room::Receive => stop.receive,
            Room::Request => stop.request,
        };
        set == self.lifts
    }
}
