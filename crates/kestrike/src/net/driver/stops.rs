//! The stops of a turn's offers: behind a get or a put that an endpoint's engine refused for room, the pass offers that engine no later request it could not admit for want of that room.
//!
//! Invariants owned by this module:
//!
//! - A STOP HOLDS ONLY WHAT THE ENGINE COULD NOT ADMIT. An engine client gives room back where a request retires or a lease of a closed request drops. Between two lifts a pass of offers does neither: it changes a client through an operation's offer and through the session policy's signal alone, and the one offer that runs a caller's code, an INVALIDATE's send through the caller's transport, lifts every stop. The receive boxes a get reserves are read from the client's configuration and its session's caps, never from the get, so behind a get refused for receive boxes the engine could admit no later get of the pass at that endpoint. A get and a put pass the one admission of the client's request table, by the session's slot cap, the peer's share, the table's free slots and the wire generations, so behind a get or a put refused for a request slot the engine could admit no later get or put. In a session whose READY states an upload share, the engine can refuse a put while a slot is free for a get, so a stop behind that put holds later puts alone. A put reserves no receive box, so a stop for receive boxes holds no put. A stop says that the engine could not admit a request and names no cause for an offer that is not made: a get behind a stop for a request slot can be short of receive boxes as well, which the engine checks first, and such a get is refused by no engine and counts under no cause. Each endpoint has its own client, with its own request table and its own reserved boxes, so one endpoint's stop holds no offer to another. An invalidate takes neither room: no stop of this module holds one and its refusal sets none. What holds an INVALIDATE back behind a send that its endpoint's transport refused is the driver's own rule, which its module states.
//! - A SIGNAL OR AN OFFERED INVALIDATE LIFTS EVERY STOP. An offer that showed the session policy a signal may have opened or ended a session. An INVALIDATE the engine left unsent may have ended its session with the requests it held. An INVALIDATE the transport took or refused ran the caller's transport inside the pass, which may have dropped a lease that an earlier client of its release board handed out, and so returned receive boxes. Behind each of the three the stops that stand are lifted, at every endpoint, for the part of the waiting queue the pass has not reached. The pass does not go back to a request it held, which waits for a later turn, and the next refusal for room sets a stop again.
//!
//! The proof rests on one premise: one thread turns the driver, so inside a pass no code runs but the pass's own calls. One thing outside the driver can still change what an engine answers inside a pass: another holder of the shard routes the clients share, on another thread, can raise a route between two offers. A request a stop holds back then meets the engine's refusal for no route in the next turn that offers it, as it would had the route moved behind the pass.

/// The room of an engine client that a get or a put waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Room {
    /// Receive boxes for a get's initial grant. A put reserves none.
    Receive,
    /// A request slot, which a get and a put take alike.
    Request,
    Upload,
}

/// One endpoint's stops: for each room, the last lift behind which a refusal for that room set its stop.
#[derive(Clone, Copy)]
struct Stop {
    receive: u64,
    request: u64,
    upload: u64,
}

/// Every endpoint's stops of the pass under way.
pub(super) struct Stops {
    /// The lifts so far. A stop stands while it carries this count, so one lift ends every endpoint's stops at once, and a pass begins with one. The count starts at one with each driver and rises by one a lift: once a turn, and once for each signal and each offered INVALIDATE of a pass. No process reaches its last value: at one lift a nanosecond that takes over five hundred years.
    lifts: u64,
    of: Box<[Stop]>,
}

impl Stops {
    /// No stop at any of `endpoints` endpoints.
    pub(super) fn new(endpoints: usize) -> Self {
        let none = Stop {
            receive: 0,
            request: 0,
            upload: 0,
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
            Room::Upload => stop.upload = self.lifts,
        }
    }

    /// Whether `endpoint`'s stop for `room` stands: its engine refused a get or a put for `room` in this pass, behind the last lift.
    pub(super) fn stands(&self, endpoint: usize, room: Room) -> bool {
        let stop = self.of[endpoint];
        let set = match room {
            Room::Receive => stop.receive,
            Room::Request => stop.request,
            Room::Upload => stop.upload,
        };
        set == self.lifts
    }
}
