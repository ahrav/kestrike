//! The session policy: one record for each peer and the one decision that says when the driver opens a session with it again.
//!
//! Invariants owned by this module:
//!
//! - PURE: [`decide`] reads the record, one signal and the passed time, and returns the next record with at most one action. It reads no clock and no engine; the driver's turn gathers the signals and carries the actions out. A test build's planted defects, read from the test's thread, are its one other input.
//! - ONE OPENING AT A TIME: [`Action::Open`] is returned only from a record with no opening in flight, and leaves the record with one. From a record that reads down it is returned only at or after the record's next-open time.
//! - BOUNDED: an opening in flight for twice the opening time `T_open = (bootstrap_attempts + 1) × bootstrap_retry_us` is abandoned, and the opening behind failed opening `k` waits at most `min(T_open × 2^k, backoff_ceiling_us)`, computed without overflow and with no jitter. An activating READY resets `k`, and so does [`Record::hastened`], which also brings a down record's next opening to no later than one opening time behind the turn in which its slot began standby recovery, and so does [`Record::anew`], the record behind a rekey. Two limits of the abandonment stand. The turn that abandons polls first, and the abandonment drops the handshake that stands pending behind that poll, which leaves without its READY each CONFIRM of that handshake whose READY that poll has not read, whether that poll sends the CONFIRM or an earlier turn sent it; a CONFIRM of an earlier handshake of the opening lost its READY before the abandonment, at the HELLO behind its spent repeats. The owner may activate the session of either CONFIRM and end the one that served, while the client refuses the READY and keeps the earlier session, from the abandonment through one backoff, at most the ceiling. In that window the requests the earlier session admits end `Expired` at their deadline, a get `Failed` where the engine's wait ends it first and a put `Unknown`; the backoff bounds the wait to the next opening, not the time to a READY that serves. And the engine ends an opening by drawing the next bootstrap sequence: at the session table's last bootstrap sequence that draw retires the peer, which ends the session that serves too, as the next opening's own draw would.
//! - An `Unrouted` refusal goes into backoff and never straight into an opening. The bound covers the refusal: a get in flight that the engine ends because the route stopped admitting its session is a request ended by its session, which opens at once as any lost session does, and the refusals behind it find that opening in flight.
//! - SILENCE is one deadline, held only while the record reads up: the floor past the admission of the oldest request that ended in silence. A datagram of the peer and a new generation clear it; a client with no such request holds none and sends no probe. A datagram of the peer is one the client's poll accepted, which the poll report's `accepted` counts: a datagram the client dropped, whoever sent it, clears nothing and is no datagram since an admission. A request shows silence only together with no accepted datagram since its admission: a put the engine ended `Unknown` behind a reply of the owner is no candidate, an operation's absent endpoint is never read as silence, and a get the caller cancelled, where the cancel reached the engine ahead of the engine's wait ending the get, shows silence only where the transport took its first GET frame in a turn ahead of the cancel's and the cancel ended it at or past the floor behind its admission. Such a get sets the deadline that a get its wait ended sets, which has come at the cancel; a get cancelled sooner shows none, also where its first frame was taken. A turn carries a cancel to the engine behind its own poll, so a get whose wait that poll ended shows silence as any get its wait ended, whatever terminal the turn writes. The engine's outcome of a cancelled put that a send call was offered a frame of is `Unknown` unless a reply of the owner settles it `Published` or `Failed`: the showing reads that outcome, whatever terminal the turn writes, and weighs an `Unknown` one as any such put. The policy takes no signal from a get that a reply of the owner decided, whatever status the reply bore, a pressure or a producer's timeout among them: the reply itself is word from the peer. The owner's PARKED answer to a get it holds parked behind a fill is such word, a datagram the client's poll accepts though it decides no request. So a get the owner answered while it was parked shows no silence however it ends, also where the owner then stops answering: that get ends `Failed` with the status of an owner that does not answer, `attempts` further retries and one wait behind the last retry that fell due ahead of its last answer, or behind the turn that handed its first GET over where none had fallen due, each on the retry interval the get's retries have doubled, since an answer sets the count of retries without an answer back and nothing else, or `Expired` at its deadline, and the client opens again only once a request admitted behind the owner's last accepted datagram ends in silence.
//! - A lost session reaches the policy as a refusal or as a request's ending: a session that a spent send sequence ended shows as `NoSession` at the next admission, and a get of the standing generation that its session ended shows at its ending, in the turn that writes its terminal, as does a sent invalidate of the standing generation at a session that its endpoint's poll withheld. A session that a rekey's commit ended reaches the policy as neither: no request is live at a commit, and the router starts the endpoint's record anew, as [`Record::anew`] states. A refusal reaches the policy only from a turn's offer: an invalidate the driver holds unoffered behind a sent one of its key and interval shows none until the turn that offers it. A put its session ended shows no lost session. It ends `Unknown`, or `NotStarted` where no send call was offered a frame of it, and is weighed as any such put: an `Unknown` one shows silence where the client's poll accepted no datagram since its admission, and else nothing. The next request offered to the endpoint while no later session of it is active is then refused with nothing sent and, with no further endpoint of its slot to take it, ends `OwnerUnavailable`; its refusal opens where the record reads up: at once behind `NoSession`, one opening time later behind `Unrouted`. A refusal that finds an opening in flight or the record down starts none. A client that submits nothing more opens nothing where the put showed no silence, no get was in flight, no sent invalidate was pending at a session its poll withheld, no operation submitted earlier still waits for an offer and the record reads up with no silence deadline that an earlier request set, and the wait for a new offer then has no wall-clock bound: an operation that still waits is offered again in a later turn, with no further submit, and its refusal opens as the next request's does, an `Unknown` put that showed silence opens at its silence deadline with no further submit, a deadline that an earlier request set opens when it comes due, with no further submit, unless an accepted datagram clears it first, and a get in flight that its session ended, a parked one among them, opens at once, as does a sent invalidate that a withheld session ended. Four items of the engine's client exist for the policy: `first_taken`, whose time the crate reads through `first_taken_us`, `abandon_opening` and the poll report's count `accepted` and its `withheld`. The policy's other signals come from the engine's state, its endings and its refusals.
//! - Only an activating READY brings the record up, with `k` at zero, so a record that reads up holds no failed opening. A record that left up for an opening or a backoff stays so until the next READY, also where the engine's earlier session still serves.
//!
//! # The heal is conditional
//!
//! The client serves again within `silence_floor_us + 2 × T_open` of the end of the request that showed the silence, under four conditions: the caller turns at each time a turn returned, since the driver names its deadlines and reads no clock, so a turn that comes late moves the opening and its bound by as much; a put or a get is admitted behind the owner's change and ends in silence, since an idle client sends no probe; the route admits the answering owner's tenure; and the handshake of the opening that silence starts activates before that opening first fails or is abandoned, with no accepted datagram clearing the deadline first. Against an owner that answers, the handshake activates before the opening first fails where the client's poll reads each CHALLENGE before the next bootstrap frame is drawn, which under turns at each returned time comes one `bootstrap_retry_us` behind the send of the HELLO it answers, and reads a READY to one of the handshake's CONFIRMs while the handshake stands pending and before the resend train behind its CHALLENGE fails; the section on replies later than one resend interval states that limit. A handshake can still activate behind its opening's failure, which this bound does not cover: where the CHALLENGE to the last HELLO of a spent train resumes it, and, where `bootstrap_attempts` is not above `CONFIRM_REPEATS`, where the READY to a CONFIRM of a spent train is read during the backoff; the section on replies later than one resend interval states both cases, the time of the first and where it passes twice the opening time. For work admitted behind the owner's change under the standing generation, a get qualifies only where the transport took its first frame and either the engine's wait decided it or the caller's cancel ended it, in a later turn than that frame's, at or past the floor behind its admission, and a put where the engine ended it `Unknown`; neither qualifies where the client's poll accepted a datagram since its admission. One such ending sets the deadline at the floor past its admission, or keeps an earlier one, and no count of such endings ends a session. An opening that the engine fails, by its spent resends or by a bootstrap frame that its session table refuses, or that the policy abandons, starts the bound anew with the next opening, which waits its backoff. An opening is judged on the passed time alone: a caller that stays away for twice the opening time across a handshake finds that opening ended in its next turn, unless that turn's poll reads the READY first. The engine fails it where that poll leaves the engine's state `Failed`, which it does where it finds the train's resends spent and where the session table refuses the next bootstrap frame, and the policy abandons it where the poll leaves it in flight, a poll that took a CHALLENGE among them. Either end counts as one failed opening, and the next opening waits its backoff.
//!
//! The end of the request that showed the silence can lie two fetch ladders behind the owner's last datagram, a fetch ladder being the time that the two retry settings of [`FetchConfig`](crate::net::FetchConfig) give a request that draws no answer. Where every request slot of the engine holds a get that stands behind the fragment that bound its manifest when the owner falls silent, each of those gets heard the owner behind its admission and shows no silence, and each ends once its retries without an answer are spent, by one of three cases of its retry clock, each of which holds where each due retry is polled at its time and the get's deadline lies behind its ending. A held fragment that binds its manifest, an advance of its receipt base and the fold of a grant each restart the clock and the count of retries together, and a get that accepts no further answer of the owner behind such a restart ends one ladder behind the poll that made it. A later fragment that the get holds above a gap, which binds nothing and moves no base, restarts the clock alone: the waits that the get then has left, a ladder less the waits of the retries it had spent, run from that fragment's poll. Two answers set a count back and leave the clock. A PARKED frame that names a get not yet decided, with its manifest bound as well as with none, sets back the count of retries without an answer and nothing else: the get's next retry falls due when it would have without that answer, its waits stay as long as its retries have doubled them, and the get ends at the end of the wait behind `attempts` further retries that draw no answer; a PARKED frame that names a decided get sets nothing back. A fragment that binds the manifest while the receive boxes have no room to hold it sets back the count of retries: the get's next retry, an ACK, falls due one first retry interval behind the last restart of its clock, and at once where that interval has passed, and the get ends one ladder behind that restart or, where the interval had passed, one ladder less that interval behind the poll that took the fragment. No request shows silence until one that the engine admitted at the owner's last datagram or behind it ends, and with every slot held such a request first waits: a get that waits in an entry of the driver's table, for a slot alone and with no put and no other get waiting ahead of it, is admitted in the turn that retires the first of the gets in flight and ends by a ladder of its own. A submit that finds no entry free is refused and queues nothing, and the time then runs from a later submit. The policy opens two fetch ladders, 1,386 ms at the shipped settings [`DEFAULT_RETRY_US`](crate::net::FetchConfig::DEFAULT_RETRY_US) and [`DEFAULT_ATTEMPTS`](crate::net::FetchConfig::DEFAULT_ATTEMPTS), and the wait of the get that waited from its admission to the hand-over of its GET, one turn under the premises, behind the poll that last restarted the retry clock and the count of retries together for the get whose slot retires first. That is the poll that took the owner's last datagram or, where the next poll folds the release of a fragment of that get, that next poll, and the opening then comes later behind that datagram by the time between the two polls. The premises are these: each due retry is polled at its time; each poll's batch has room for every frame that is due, and the transport takes each frame in the poll that offers it; one of those two polls restarted the retry clock and the count of retries together for each get in flight; a get waits in an entry when the first slot retires, and no put that waits takes a slot ahead of that get's ending: a put that ends `Unknown` shows silence at its own ending, and a put that takes the only freed slot and is due by the next poll is decided there with no frame of it offered to a send call, shows no silence and retires in that turn, whose offers admit the get, one turn late, where no other put and no other get waits ahead of it; no get's deadline lies ahead of its ladder's end, and no caller cancels a get in flight, which frees its slot ahead of that end; the floor is no longer than one ladder; and the record reads up when the get that waited ends. With a slot free under the same premises, a get that the engine admits at that datagram or behind it ends by its own ladder, and the policy opens one ladder behind the turn that hands its GET over. That is the turn that follows its admission where that turn's poll has room for the GET in its batch, and a later turn otherwise; the wait from the admission to the hand-over is counted apart from the ladder. Each is a time to an opening under those premises and no bound of service.
//!
//! The floor is the grace of an owner whose other traffic the client accepts inside it. It is no grace of a lone put's own late reply once the put has ended and its engine request is retired: the client then drops that reply, as the limits of the count state. The request retires in the call that shows the policy the put's ending, or, while the device holds a source slot of the put, in the first later turn behind the device's return of it; a RESULT or an ERROR of the put that the upload core takes ahead of that retirement is accepted and clears the deadline. An owner whose datagrams come later than a request's wait and the floor, while its handshakes complete, is opened again once a floor for as long as such requests end, and each READY ends the requests in flight. A get has no grace beyond its own wait. The wait ends the get at the client and queues a CANCEL. The owner sends replies for it until it takes that CANCEL, and a duplicate GET frame that it takes behind the CANCEL draws a replay of the request's cached ending while the owner still holds that ending and its reply ring has room, and nothing where it holds none, as behind a CANCEL it took ahead of every GET of the request, but for a duplicate that the owner refuses for a wire slot still bound to an earlier request: that one draws the refusal again, with no cached ending, and the client's poll accepts it as a datagram. A get that a healthy owner answers later than the get's wait still ends in silence unless the client's poll accepted a datagram since its admission, whatever the floor. A reply of the get can still arrive in the turn that ends it or behind it. Accepted by the poll of the turn that ends the get, it keeps the get from showing silence. Accepted by a later poll while the record still reads up, it clears the deadline the get set, as the section on the owner's voice states. Accepted behind the opening that the deadline started, it clears nothing. A get the owner parked behind a fill draws such datagrams: the owner answers its GET frames with PARKED frames, one queued answer at most for a request, where its reply ring has room, and an answer the ring cannot queue is dropped. Each such answer that the client's poll accepts while the get it names is undecided, with the get's manifest bound as well as with none, sets the get's count of retries without an answer back and changes nothing else, so with the fetch setting `attempts` above 0 the get's retries are not spent while an answer is accepted ahead of each retry that falls due, and with `attempts` of 0 an answered get ends at its first retry time as an unanswered one does. The owner holds the get parked no longer than the wait a GET frame of it names, which is the time left to the get's deadline in whole milliseconds rounded up, at least one and at most what the frame's 32 bits hold, about 49.7 days, then capped at the owner's own limit and counted from the owner's receipt of that frame, the earliest such end where the get's frames name several, and ends it there by a reply of its own. It ends the get sooner, by a reply of its own as well, where the fill ends with no publication, with the producer's failure or as missing where the fill left none, and where its read admission refuses reads. A publication ahead of the wait's end owes the get a visit of the owner. The visit starts the read only while the owner admits reads and the get's deadline at the owner is ahead; else it ends the get with that cause. Behind a read that started, the get completes once all its fragments are accepted while the get is undecided. Its own ACK retries behind the fragment that binds its manifest, once spent without an answer, end it ahead of its deadline. A datagram accepted since the get's admission keeps the get's later wait from showing silence. Silence cannot tell a pause of the client's own from the owner's. Where the client's poll accepted no datagram since a get's admission, a port of the client's that takes the get's first frame and then delivers nothing of the owner's, through a pause or through a recovery that holds the caller's turn past the get's wait and the floor, ends that get's wait as a silent owner does: the policy, where its record reads up, then opens at the due silence deadline over a quiet, healthy owner, and that opening's READY ends the session that served. A port that refuses every send of a put while the opening's own frames pass it costs the same with no frame of the put sent: a send call was offered the put's BEGIN, so the put ends `Expired` at the caller and `Unknown` at the engine, and with no datagram accepted since its admission and the generation unchanged it shows silence, so the passed time opens once the floor is due, over a healthy owner.
//!
//! # Replies later than one resend interval
//!
//! Each bootstrap frame the client sends, a HELLO or a CONFIRM, a repeat included, bears the next bootstrap sequence. A CHALLENGE changes the client's handshake only where the client's last bootstrap frame is a HELLO and the CHALLENGE echoes it. A READY activates only the handshake that stands pending, and only where it echoes one of that handshake's CONFIRMs, the first or a repeat, so the client takes the READY to a CONFIRM it has since repeated. A poll receives ahead of its own bootstrap resend, and the send of a bootstrap frame sets the next resend one `bootstrap_retry_us` ahead. So, against an owner that answers, a CHALLENGE is taken where the client's poll reads it before the next bootstrap frame is drawn, and under turns at each returned time that draw comes one `bootstrap_retry_us` behind the send of the HELLO the CHALLENGE answers. That time holds the path both ways, the owner's answering turn and the client's own turn. The opening time is no allowance for a CHALLENGE: one read behind the next draw cannot change the handshake, however much of the opening time is left. Two CHALLENGEs later than the interval are still taken: the one that answers the last HELLO of a spent train, since the train's failure draws no frame, and one that a late turn reads ahead of its own draw.
//!
//! A READY counts for as long as its handshake stands pending, and three draws end that: the HELLO behind the CONFIRM's spent repeats, the abandonment of the opening, and the HELLO of the next opening. A rekey's commit ends it as well, with every session of its client. Where `bootstrap_attempts` is above `CONFIRM_REPEATS`, the repeats one CONFIRM gets, the client draws the HELLO behind those repeats one interval behind the last of them, under turns at each returned time and where the transport takes each repeat in the turn that draws it: a READY read later than `(CONFIRM_REPEATS + 1) × bootstrap_retry_us` behind the send of the handshake's first CONFIRM opens no session, and every train ends in a HELLO, so the list below states what a service reads there. A repeat that the transport refuses waits for its send and the next draw waits one interval behind that send, so the HELLO comes later by the time the repeat waited and a READY counts that much longer. Where it is not, a train behind a CHALLENGE ends in a CONFIRM and its failure draws no frame, and the READY to a CONFIRM of that train activates where the client's poll reads it before the next bootstrap frame is drawn, the HELLO of the next opening, one backoff behind the train's failure. A READY read behind the draw that dropped its handshake is refused: the owner activated a session on a CONFIRM of that handshake, which ended the earlier one there, and the client keeps the earlier one until a later opening completes. The session model states the matching premise for its stable network, which delays no frame past a client's retry timer (`quint/session.qnt`).
//!
//! What a service reads while every CHALLENGE stays later than the interval and every train ends in a HELLO:
//!
//! - Each opening the policy starts fails with its HELLO train spent, and the policy counts it. The CHALLENGE to the train's last HELLO, read ahead of the next opening's HELLO, then resumes the handshake, and the session opens where the READY to one of that handshake's CONFIRMs is read while it stands pending. With one reply time for the CHALLENGE and for the READY, from the send of the frame each answers to the client's read of it, and where the READY to the handshake's first CONFIRM is the one the client reads, the session opens `bootstrap_attempts × bootstrap_retry_us + 2 × reply time` behind the opening's first HELLO. Where that READY or its CONFIRM is lost and the READY to a repeat is the first read, it opens one `bootstrap_retry_us` later for each repeat up to the one answered, that one included. That is later than the opening time, so the heal's bound, which rests on activation before the opening first fails, does not cover it, and with the first CONFIRM answered it passes twice the opening time where twice the reply time passes `(bootstrap_attempts + 2) × bootstrap_retry_us`.
//! - Where each READY is read behind the HELLO that follows its CONFIRM's spent repeats, no session opens, for as long as it lasts. A late CHALLENGE that is still taken brings a CONFIRM, and a CONFIRM that the owner takes can activate a new session there, which retires the session that served and its work at the owner, while the client keeps its earlier epoch. The owner then refuses every frame of that epoch and answers none: a get ends `Expired` at its deadline, or `Failed` where the engine's wait ends it first, and a put the engine admitted ends `Expired` at its deadline, or `Unknown` where the engine's resends run out first.
//! - The backoff spaces the openings the policy starts and not the handshakes a late CHALLENGE resumes, each of which the policy takes as the opening in flight. Where the CHALLENGE to a train's last HELLO is read ahead of the next opening's HELLO, the client goes on sending bootstrap frames, train behind train. Inside a train each frame is drawn one resend interval behind the send of the one before, under turns at each returned time; a spent train draws nothing, and the first CONFIRM of the next train is drawn in the poll that accepts the CHALLENGE, so the gap between two trains is the wait for that CHALLENGE and no resend interval. That is not bounded by one backoff, and a READY ends it where it activates, which takes a handshake that still stands pending and an echo of one of its CONFIRMs. A CHALLENGE read behind that HELLO is stale, and the openings then follow the backoff.
//! - One get whose wait ends ahead of its reply, with no datagram accepted since its admission, is enough to start an opening beside a session that served: the get ends in silence, and where no accepted datagram clears the deadline the policy opens. Where the READY is read while its handshake stands pending, that opening brings the next session as the first item states, and the next get is served under it where that get's own wait holds its reply.
//!
//! # The flow an opening rides
//!
//! On the native transport the base flow in each direction runs from the sender's base port, source offset 0, to the peer's base port, and every opening the policy starts rides that flow in each direction. Loss of that flow in either direction prevents a new session while it lasts. The policy promises no recovery over another flow and no retry on another slot or flow. Reopening between two endpoints still requires the same base flow each way.
//!
//! The policy judges silence by peer: the witness that the owner was heard is a datagram of that peer since a request's admission, counted by the client's poll, which names no flow. A dead flow does not read as silence while another flow of that peer delivers datagrams the client accepts.
//!
//! # What counts as the owner's voice
//!
//! The count the code reads is the poll report's `accepted`: of the datagrams a poll received, those the client did not drop, each from the owner, parsed, authenticated, admitted by the session table and the shard route and handed to the core its kind reaches; a fetch frame so admitted counts whether or not a get takes it, but for a DATA frame that a live get wants and whose body crc fails. It is the third item of the engine's client this policy rests on, beside `first_taken` and `abandon_opening`. The driver takes its count of the peer's datagrams and its signal [`Signal::Heard`] from that field alone, for the comparison at a request's admission and for the clearing of the deadline alike; it reads the count the hub's one receive returned, strangers among them, only for the time of its next turn. A datagram the client drops is no word of the owner's: another sender's, one that does not parse or does not authenticate, a frame of an earlier session, a copy the replay window refuses. It keeps no request from showing silence and clears no deadline, so a client behind an owner relaunched in place opens again while such datagrams arrive. A delayed reply of a get that has ended, where the standing session admits it at its sequence and the shard route admits it, is word of the owner: it clears a deadline as any other accepted datagram does, the one that get's own silence set among them.
//!
//! Three limits of the count stand:
//!
//! - Two kinds count with no sequence check: a copy of the standing session's READY, and an ownership frame of a kind other than HOLDER that the shard routes take. Each still clears a set deadline and counts as a datagram since an admission. While such copies arrive behind an owner that left, the requests the earlier session admits keep ending `Expired` at their deadline, a get `Failed` where the engine's wait ends it first and a put `Unknown`, and none of them shows silence.
//! - A healthy owner all of whose datagrams since a request's admission the client dropped reads as silent: a late reply to a put already ended and retired, a copy, a frame the route or a core refuses. It is opened again, once a floor, and at that opening's READY the gets in flight end `Failed`, one the caller cancelled `Cancelled`, and the puts `Unknown`, or `NotStarted` where no send call was offered a frame of one; a request at or past its deadline in that READY's turn ends `Expired` there, or `NotStarted` where it is a put the engine never admitted. A put under a withdrawn route is such a request: where the one datagram since its admission is the owner's reply, which the shard route refuses and the client drops, the put ends `Unknown` and shows silence, and the driver opens the session one floor past the put's admission unless an accepted datagram, a new generation or the backoff of an `Unrouted` refusal comes first.
//! - The count holds what the polls' receive calls returned, one call of at most one batch a turn, and nothing the transport still holds. Where the silence deadline comes due in a turn whose receive returned a full batch of datagrams the client dropped, any sender's, the driver opens though a datagram of the owner stands in the transport behind them. A later poll accepts that datagram, but the record then holds an opening, which no datagram ends, and at that opening's READY the requests in flight end as under the limit above. On a transport whose receive refuses frames itself, or returns none while it holds some, the same opening follows a receive of fewer than a batch, so a full batch is the link's boundary and not the only one.
//!
//! # Observing an activation
//!
//! The record's generation is the driver's count of the activations it saw, and [`Signal::Activated`] is shown for each of them and for no other. By EVERY ACTIVATION IS SEEN of the driver's invariants they are the activations the engine accepted, each in the turn whose poll took its READY: the session table refuses a CHALLENGE that echoes a CONFIRM, so no receive batch holds an activation that the turn's two reads of the engine's state do not show.

use crate::net::client::ClientConfig;

use super::DriverError;
#[cfg(test)]
use crate::net::driver_tests::{Plant, planted};

/// The two values of the session policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPolicy {
    /// The most microseconds an opening waits behind a failed one. At or above the opening time `T_open = (bootstrap_attempts + 1) × bootstrap_retry_us` of each of the driver's clients, which is above zero.
    pub backoff_ceiling_us: u64,
    /// The least microseconds from the admission of a request that ended in silence to the opening that silence starts: the opening comes at the later of that request's end and this floor past its admission, unless a datagram the client's poll accepted clears the deadline first. A request ends in silence only as a put the engine ended `Unknown`, a get the engine's wait ended with its first GET frame taken, or a get the caller's cancel ended at or past this floor behind its admission with its first GET frame taken in an earlier turn, each with no datagram accepted since its admission; an invalidate shows none, and neither does a get the caller cancelled sooner than this floor behind its admission, where the cancel reached the engine ahead of the engine's wait ending the get. A turn carries a cancel to the engine behind its own poll, so a get whose wait that poll ended shows silence as any get its wait ended, whatever terminal the turn writes. An idle client sends no probe. At or above the larger retry interval of the client's fetch and upload. The floor promises no resend and no reply inside it: a get can end ahead of its first resend. The wait ends the get at the client and queues a CANCEL. The owner sends replies for it until it takes that CANCEL, and a duplicate GET frame that it takes behind the CANCEL draws a replay of the request's cached ending while the owner still holds that ending and its reply ring has room, and nothing where it holds none, but for a duplicate that the owner refuses for a wire slot still bound to an earlier request: that one draws the refusal again, and the client's poll accepts it as a datagram. A reply of the get that the poll of the turn that ends the get accepts keeps the get from showing silence. One that a later poll accepts while the record still reads up clears the deadline the get set, as the module's section on the owner's voice states. One accepted behind the opening that the deadline started clears nothing.
    pub silence_floor_us: u64,
}

impl SessionPolicy {
    /// Judges these two values for a driver whose client runs under `client`, by the bounds' own check, and keeps nothing of the bounds. A caller that refuses a configuration ahead of the driver's build calls this and copies no bound; the build runs the same check again.
    ///
    /// # Errors
    ///
    /// As the bounds' check refuses: `BackoffCeiling`, then `SilenceFloor`.
    pub(crate) fn check(&self, client: &ClientConfig) -> Result<(), DriverError> {
        Bounds::new(*self, client).map(drop)
    }
}

/// A policy's values checked against its client's timing, with the opening time they give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) struct Bounds {
    /// `T_open`: the time in which the engine fails an opening no owner answers.
    open_us: u64,
    ceiling_us: u64,
    floor_us: u64,
}

impl Bounds {
    /// The bounds `policy` gives a driver whose client runs under `client`.
    ///
    /// # Errors
    ///
    /// `BackoffCeiling` where the opening time is zero or passes `u64`, or the ceiling lies below it, then `SilenceFloor` where the floor lies below the larger retry interval of fetch and upload. An opening time of zero would abandon every opening in the turn behind its start.
    pub(in crate::net) fn new(
        policy: SessionPolicy,
        client: &ClientConfig,
    ) -> Result<Self, DriverError> {
        let open_us = (u64::from(client.bootstrap_attempts) + 1)
            .checked_mul(client.bootstrap_retry_us)
            .filter(|open_us| (1..=policy.backoff_ceiling_us).contains(open_us))
            .ok_or(DriverError::BackoffCeiling)?;
        if policy.silence_floor_us < client.fetch.retry_us.max(client.upload.retry_us) {
            return Err(DriverError::SilenceFloor);
        }
        Ok(Self {
            open_us,
            ceiling_us: policy.backoff_ceiling_us,
            floor_us: policy.silence_floor_us,
        })
    }

    /// The wait behind failed opening `failed`: `min(T_open × 2^failed, backoff_ceiling_us)`. The product is taken in 128 bits, where an opening time of 64 bits shifted by at most 64 fits.
    fn backoff_us(&self, failed: u32) -> u64 {
        let scaled = u128::from(self.open_us) << failed.min(u64::BITS);
        scaled.min(u128::from(self.ceiling_us)) as u64
    }

    /// When an opening that began at `began_us` is abandoned: twice the opening time later.
    fn abandon_us(&self, began_us: u64) -> u64 {
        began_us.saturating_add(self.open_us.saturating_mul(2))
    }

    /// The silence deadline a request admitted at `admitted_us` sets.
    fn silence_us(&self, admitted_us: u64) -> u64 {
        #[cfg(test)]
        if planted(Plant::ZeroFloor) {
            return admitted_us;
        }
        admitted_us.saturating_add(self.floor_us)
    }
}

/// Where the peer's session stands for the policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) enum Standing {
    /// The policy counts on no session and holds no opening in flight; one may start at `next_open_us`.
    Down { next_open_us: u64 },
    /// An opening is in flight since `began_us`.
    Opening { began_us: u64 },
    /// The session of the record's generation serves. `silence_us` is the deadline at which the driver opens again unless a datagram the client's poll accepted clears it first; `None` while no request ended in silence.
    Up { silence_us: Option<u64> },
}

/// The policy's record of one peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) struct Record {
    /// The driver's count of activating READYs, which stands at `u64::MAX`, its last value. A request counts toward a trigger only when it was admitted under this generation, and none admitted at the last value does, since sessions no longer differ by it there.
    pub(in crate::net) generation: u64,
    /// Openings that failed since the last activating READY, the last hastening or the last rekey: the exponent `k` of the next backoff.
    pub(in crate::net) failed: u32,
    pub(in crate::net) standing: Standing,
}

impl Record {
    /// The record of a driver before its first turn: down, with an opening due at once.
    pub(in crate::net) const START: Self = Self {
        generation: 0,
        failed: 0,
        standing: Standing::Down { next_open_us: 0 },
    };

    /// The record behind a rekey, which ended the peer's session and any opening in flight: as at the driver's first turn, down with an opening due at once and no failed one behind it, at the generation it held.
    pub(super) fn anew(self) -> Self {
        Self {
            generation: self.generation,
            ..Self::START
        }
    }

    /// The earliest time at which [`Signal::Tick`] alone changes the record: the next-open time, the abandonment of the opening in flight, or the silence deadline.
    pub(super) fn wake_us(&self, bounds: &Bounds) -> Option<u64> {
        match self.standing {
            Standing::Down { next_open_us } => Some(next_open_us),
            Standing::Opening { began_us } => Some(bounds.abandon_us(began_us)),
            Standing::Up { silence_us } => silence_us,
        }
    }

    /// Whether the session of the record's generation serves.
    pub(in crate::net) fn up(&self) -> bool {
        matches!(self.standing, Standing::Up { .. })
    }

    /// The record of a peer at `now_us`, the turn in which its slot began standby recovery behind the leaving of the slot's serving peer: its count of failed openings is zero, and where it reads down its next opening comes no later than one opening time behind `now_us`. A standby whose openings failed while the slot's owner served has backed off toward the ceiling; the owner's leaving is the one event that makes an answer of the standby likely, so the backoff starts anew there.
    ///
    /// The reset stands outside [`decide`] and keeps its bounds: it returns no action, so it starts no opening and ends none; it moves a next-open time only earlier, and never before one opening time behind `now_us`; and it leaves a record that reads up, or that holds an opening in flight, at its standing and its generation. The driver hastens the other peers of the slot that was left, once, at the recovery's beginning, never the peer that left and never a peer of another slot. It hastens no one where the peer that left held its slot's fault, which served nothing, where that peer's generation never held the slot's route, or where another peer of the slot reads up and holds the route.
    pub(in crate::net) fn hastened(self, bounds: &Bounds, now_us: u64) -> Self {
        let standing = match self.standing {
            Standing::Down { next_open_us } => Standing::Down {
                next_open_us: next_open_us.min(now_us.saturating_add(bounds.open_us)),
            },
            standing @ (Standing::Opening { .. } | Standing::Up { .. }) => standing,
        };
        Self {
            failed: 0,
            standing,
            ..self
        }
    }
}

/// What a turn observed, one signal a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) enum Signal {
    /// Time passed and nothing else.
    Tick,
    /// The engine accepted an activating READY.
    Activated,
    /// The engine's state reads `Failed`: its last opening spent its resends, the policy abandoned it, or the session table refused it.
    Failed,
    /// The engine's state reads `Opening`: an opening of the policy's, or one a late CHALLENGE reopened.
    Reopened,
    /// The engine refused a request with `NoSession`, or a get admitted under the record's generation was ended by its session. A put its session ended shows [`Silent`](Self::Silent) or nothing.
    Lost,
    /// The engine refused a request with `Unrouted`, an operation passed the endpoint over for its slot's fault, or the endpoint's slot recovers a standby and this one's record reads up over no route: at the leaving of the slot's serving endpoint, or at the activating READY that brought this record up over a session that does not hold the slot's route.
    Unrouted,
    /// A request admitted under the record's generation at `admitted_us` ended in silence: a put ended `Unknown`, or a get ended by the engine's wait with its first GET frame taken, and the client's poll accepted no datagram since that admission.
    Silent {
        admitted_us: u64,
    },
    GivenUp {
        admitted_us: u64,
        ended_us: u64,
    },
    /// The client's poll accepted a datagram: one from the owner that the client did not drop.
    Heard,
}

/// What the driver does with the engine's client for one decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::net) enum Action {
    /// Open a session.
    Open,
    /// End the opening in flight.
    Abandon,
}

/// The policy's one decision: the record and the action that follow `record` on `signal` at `now_us`.
///
/// - `Tick` opens from down at the next-open time and from up at the silence deadline, and abandons an opening in flight for twice the opening time, which counts as a failed one.
/// - `Activated` starts the next generation: up, no silence deadline, `k` zero. At its last value the generation stands.
/// - `Failed` ends the opening in flight as failed opening `k`: down until `now_us` plus the backoff of `k`, and `k` one more.
/// - `Reopened` takes an opening the record does not hold as the one in flight, begun at `now_us`, so none starts beside it.
/// - `Lost` opens at once from up, and `Unrouted` goes from up to down for the backoff of `k`, which from up is one opening time; neither changes a record that does not read up, so each acts once a generation.
/// - `Silent` sets the silence deadline of a record that reads up to the floor past the admission, or keeps an earlier one; `Heard` clears it.
/// - `GivenUp` applies the `Silent` deadline rule when `ended_us` is at least `admitted_us` plus the floor.
///
/// Every other pair leaves the record as it was. The engine's `Failed` and `Opening` are read in every turn they stand, so their signals repeat, and a repeat finds the record already down or already opening.
pub(in crate::net) fn decide(
    bounds: &Bounds,
    record: Record,
    signal: Signal,
    now_us: u64,
) -> (Record, Option<Action>) {
    let stand = |standing| Record { standing, ..record };
    let opening = Standing::Opening { began_us: now_us };
    let backed_off = Standing::Down {
        next_open_us: now_us.saturating_add(bounds.backoff_us(record.failed)),
    };
    // The record behind an opening that ended without a session: the next one waits the backoff of this one's `k`.
    let behind = Record {
        failed: record.failed.saturating_add(1),
        standing: backed_off,
        ..record
    };
    let silenced = |standing: Option<u64>, admitted_us: u64| {
        let set = bounds.silence_us(admitted_us);
        Standing::Up {
            silence_us: Some(standing.map_or(set, |earlier| earlier.min(set))),
        }
    };
    match (signal, record.standing) {
        (Signal::Tick, Standing::Down { next_open_us }) if now_us >= next_open_us => {
            (stand(opening), Some(Action::Open))
        }
        (Signal::Tick, Standing::Opening { began_us }) if now_us >= bounds.abandon_us(began_us) => {
            (behind, Some(Action::Abandon))
        }
        (
            Signal::Tick,
            Standing::Up {
                silence_us: Some(silence_us),
            },
        ) if now_us >= silence_us => (stand(opening), Some(Action::Open)),
        (Signal::Activated, _) => {
            // At its last value the count stands, as the driver's text has it.
            let activated = Record {
                generation: record.generation.saturating_add(1),
                failed: 0,
                standing: Standing::Up { silence_us: None },
            };
            #[cfg(test)]
            if planted(Plant::ExponentKept) {
                let kept = Record {
                    failed: record.failed,
                    ..activated
                };
                return (kept, None);
            }
            (activated, None)
        }
        (Signal::Failed, Standing::Opening { .. }) => (behind, None),
        (Signal::Reopened, Standing::Down { .. } | Standing::Up { .. }) => (stand(opening), None),
        (Signal::Lost, Standing::Up { .. }) => (stand(opening), Some(Action::Open)),
        #[cfg(test)]
        (Signal::Unrouted, Standing::Up { .. }) if planted(Plant::WithheldRowRemoved) => {
            (record, None)
        }
        (Signal::Unrouted, Standing::Up { .. }) => (stand(backed_off), None),
        (Signal::Silent { admitted_us }, Standing::Up { silence_us }) => {
            (stand(silenced(silence_us, admitted_us)), None)
        }
        (
            Signal::GivenUp {
                admitted_us,
                ended_us,
            },
            Standing::Up { silence_us },
        ) if ended_us >= bounds.silence_us(admitted_us) => {
            (stand(silenced(silence_us, admitted_us)), None)
        }
        (Signal::Heard, Standing::Up { .. }) => (stand(Standing::Up { silence_us: None }), None),
        // Each signal and each standing is named, so a new one meets no silent row.
        (
            Signal::Tick
            | Signal::Failed
            | Signal::Reopened
            | Signal::Lost
            | Signal::Unrouted
            | Signal::Silent { .. }
            | Signal::GivenUp { .. }
            | Signal::Heard,
            Standing::Down { .. } | Standing::Opening { .. } | Standing::Up { .. },
        ) => (record, None),
    }
}

/// Kani proofs of [`decide`], one decision over every record, signal and time.
///
/// Bounds: the opening time, the ceiling and the floor are symbolic `u64`s with the opening time above zero and the ceiling at or above it, as [`Bounds::new`] leaves them. The record's generation is any `u64`, its count of failed openings any `u32`, and its standing any of the three with any time and any silence deadline; a record that reads up behind a failed opening is among them, though no decision gives one. The signal is any of the nine with any admission time and any ending time, and the passed time any `u64`. The proofs hold no loop. They cover one decision: what a run of decisions does, the driver's gathering of the signals and the engine's handshake are the link cases' to show.
#[cfg(kani)]
mod verification {
    use super::{Action, Bounds, Record, Signal, Standing, decide};

    fn bounds() -> Bounds {
        let bounds = Bounds {
            open_us: kani::any(),
            ceiling_us: kani::any(),
            floor_us: kani::any(),
        };
        kani::assume(0 < bounds.open_us && bounds.open_us <= bounds.ceiling_us);
        bounds
    }

    fn record() -> Record {
        let time: u64 = kani::any();
        let standing = match kani::any::<u8>() {
            0 => Standing::Down { next_open_us: time },
            1 => Standing::Opening { began_us: time },
            2 => Standing::Up { silence_us: None },
            _ => Standing::Up {
                silence_us: Some(time),
            },
        };
        Record {
            generation: kani::any(),
            failed: kani::any(),
            standing,
        }
    }

    fn signal() -> Signal {
        match kani::any::<u8>() {
            0 => Signal::Tick,
            1 => Signal::Activated,
            2 => Signal::Failed,
            3 => Signal::Reopened,
            4 => Signal::Lost,
            5 => Signal::Unrouted,
            6 => Signal::Silent {
                admitted_us: kani::any(),
            },
            7 => Signal::GivenUp {
                admitted_us: kani::any(),
                ended_us: kani::any(),
            },
            8 => Signal::Heard,
            _ => {
                kani::assume(false);
                Signal::Tick
            }
        }
    }

    /// `sum`, a sum of two `u64`s taken in 128 bits, stopped at the end of `u64`.
    fn stopped(sum: u128) -> u64 {
        if sum > u128::from(u64::MAX) {
            u64::MAX
        } else {
            sum as u64
        }
    }

    /// The wait behind failed opening `failed`, by the cases of the rule: the opening time doubled `failed` times where 64 bits hold it, capped at the ceiling; else the ceiling.
    fn backoff_us(bounds: &Bounds, failed: u32) -> u64 {
        if failed < u64::BITS && bounds.open_us <= u64::MAX >> failed {
            (bounds.open_us << failed).min(bounds.ceiling_us)
        } else {
            bounds.ceiling_us
        }
    }

    /// The rule as a reference, stated standing by standing with every sum of times taken in 128 bits and stopped at the end of `u64`: the record and the action one decision returns for `record` on `signal` at `now_us`. Each inner match names every signal.
    fn reference(
        bounds: &Bounds,
        record: Record,
        signal: Signal,
        now_us: u64,
    ) -> (Record, Option<Action>) {
        let wide = |time: u64| u128::from(time);
        let stand = |standing| Record { standing, ..record };
        let opening = stand(Standing::Opening { began_us: now_us });
        let backed_off = Standing::Down {
            next_open_us: stopped(wide(now_us) + wide(backoff_us(bounds, record.failed))),
        };
        let behind = Record {
            failed: if record.failed == u32::MAX {
                u32::MAX
            } else {
                record.failed + 1
            },
            standing: backed_off,
            ..record
        };
        if signal == Signal::Activated {
            let activated = Record {
                generation: if record.generation == u64::MAX {
                    u64::MAX
                } else {
                    record.generation + 1
                },
                failed: 0,
                standing: Standing::Up { silence_us: None },
            };
            return (activated, None);
        }
        match record.standing {
            Standing::Down { next_open_us } => match signal {
                Signal::Tick if now_us >= next_open_us => (opening, Some(Action::Open)),
                Signal::Reopened => (opening, None),
                Signal::Tick
                | Signal::Activated
                | Signal::Failed
                | Signal::Lost
                | Signal::Unrouted
                | Signal::Silent { .. }
                | Signal::GivenUp { .. }
                | Signal::Heard => (record, None),
            },
            Standing::Opening { began_us } => {
                let ends_us = stopped(wide(began_us) + 2 * wide(bounds.open_us));
                match signal {
                    Signal::Tick if now_us >= ends_us => (behind, Some(Action::Abandon)),
                    Signal::Failed => (behind, None),
                    Signal::Tick
                    | Signal::Activated
                    | Signal::Reopened
                    | Signal::Lost
                    | Signal::Unrouted
                    | Signal::Silent { .. }
                    | Signal::GivenUp { .. }
                    | Signal::Heard => (record, None),
                }
            }
            Standing::Up { silence_us } => match signal {
                Signal::Tick => match silence_us {
                    Some(deadline_us) if now_us >= deadline_us => (opening, Some(Action::Open)),
                    _ => (record, None),
                },
                Signal::Lost => (opening, Some(Action::Open)),
                Signal::Reopened => (opening, None),
                Signal::Unrouted => (stand(backed_off), None),
                Signal::Silent { admitted_us } | Signal::GivenUp { admitted_us, .. } => {
                    let set_us = stopped(wide(admitted_us) + wide(bounds.floor_us));
                    if let Signal::GivenUp { ended_us, .. } = signal
                        && ended_us < set_us
                    {
                        return (record, None);
                    }
                    let kept_us = match silence_us {
                        Some(earlier_us) if earlier_us < set_us => earlier_us,
                        _ => set_us,
                    };
                    let silent = Standing::Up {
                        silence_us: Some(kept_us),
                    };
                    (stand(silent), None)
                }
                Signal::Heard => (stand(Standing::Up { silence_us: None }), None),
                Signal::Activated | Signal::Failed => (record, None),
            },
        }
    }

    /// One decision over every record, signal, time and exponent keeps the policy's bounds, each asserted on the decision's own result, and is the reference's, record and action alike.
    ///
    /// - One opening at a time: `Open` is returned only from a record with no opening in flight and leaves one begun at the passed time, and an opening in flight is never begun again.
    /// - The next-open time: from down, `Open` is returned exactly on `Tick` at or after it; from up, exactly on `Lost` and on `Tick` at or after a silence deadline.
    /// - The end at twice the opening time: `Abandon` is returned exactly on `Tick` for an opening that old, or at the last microsecond of `u64`, where the stopped sum stands.
    /// - The backoff without overflow: a record that goes down waits from the passed time the wait of [`backoff_us`], which lies between the opening time and the ceiling, the sum stopped at the end of `u64`; an opening that ends without a session, and nothing else, raises the count by one, stopped at the end of `u32`.
    /// - `Unrouted` into backoff: it returns no action and starts no opening.
    /// - The generation: `Activated` gives the next generation, or the last one where the record holds it, up, with no silence deadline and a count of zero, and no other signal changes the generation.
    #[kani::proof]
    fn one_decision_keeps_the_session_policys_bounds_over_every_record_signal_and_time() {
        let (bounds, record, signal) = (bounds(), record(), signal());
        let now_us: u64 = kani::any();
        let (next, action) = decide(&bounds, record, signal, now_us);

        let (began, up) = match record.standing {
            Standing::Opening { began_us } => (Some(began_us), false),
            Standing::Up { .. } => (None, true),
            Standing::Down { .. } => (None, false),
        };
        let opens = action == Some(Action::Open);
        let abandons = action == Some(Action::Abandon);
        match next.standing {
            Standing::Opening { began_us } => {
                assert!(began.is_none_or(|standing_us| standing_us == began_us));
                assert!(began.is_some() || began_us == now_us);
            }
            Standing::Down { .. } | Standing::Up { .. } => assert!(!opens),
        }
        assert!(!(opens && began.is_some()), "no opening starts beside one");
        if let Standing::Down { next_open_us } = record.standing {
            assert!(opens == (signal == Signal::Tick && now_us >= next_open_us));
        }
        if let Standing::Up { silence_us } = record.standing {
            let due = silence_us.is_some_and(|deadline_us| now_us >= deadline_us);
            assert!(opens == (signal == Signal::Lost || (signal == Signal::Tick && due)));
        }
        let old = began.is_some_and(|began_us| {
            u128::from(now_us) >= u128::from(began_us) + 2 * u128::from(bounds.open_us)
                || now_us == u64::MAX
        });
        assert!(abandons == (signal == Signal::Tick && old));

        let waits = backoff_us(&bounds, record.failed);
        assert!(bounds.open_us <= waits && waits <= bounds.ceiling_us);
        let until = u128::from(now_us) + u128::from(waits);
        if let Standing::Down { next_open_us } = next.standing
            && next.standing != record.standing
        {
            assert!(next_open_us == stopped(until));
        }
        let ended = began.is_some()
            && !matches!(next.standing, Standing::Opening { .. })
            && signal != Signal::Activated;
        let raised = record.failed.checked_add(1).unwrap_or(u32::MAX);
        if signal != Signal::Activated {
            assert!(next.failed == if ended { raised } else { record.failed });
            assert!(next.generation == record.generation);
        } else {
            let activated = Record {
                generation: record.generation.checked_add(1).unwrap_or(u64::MAX),
                failed: 0,
                standing: Standing::Up { silence_us: None },
            };
            assert!(next == activated && action.is_none());
        }
        if signal == Signal::Unrouted {
            assert!(action.is_none(), "an unrouted refusal opens nothing");
        }
        assert!((next, action) == reference(&bounds, record, signal, now_us));

        kani::cover!(opens && began.is_none() && !up);
        kani::cover!(opens && up && signal == Signal::Tick);
        kani::cover!(opens && signal == Signal::Lost);
        kani::cover!(signal == Signal::Reopened && began.is_none() && !up);
        kani::cover!(abandons && record.failed == u32::MAX);
        kani::cover!(
            ended && !abandons && record.failed < 64 && bounds.open_us > u64::MAX >> record.failed
        );
        kani::cover!(ended && until > u128::from(u64::MAX));
        kani::cover!(signal == Signal::Unrouted && up);
        kani::cover!(signal == Signal::Activated && record.failed > 0);
        kani::cover!(signal == Signal::Activated && record.generation == u64::MAX);
        if let Signal::GivenUp {
            admitted_us,
            ended_us,
        } = signal
        {
            let set_us = u128::from(admitted_us) + u128::from(bounds.floor_us);
            kani::cover!(up && u128::from(ended_us) >= set_us && next != record);
            kani::cover!(up && u128::from(ended_us) < set_us && next == record);
        }
    }

    /// The control: the planted decision reads an `Unrouted` refusal as a lost session, which sends it straight into an opening. It differs from the reference exactly from a record that reads up, where the reference returns no action and backs off.
    #[kani::proof]
    fn the_planted_decision_that_opens_on_an_unrouted_refusal_differs_from_the_rule() {
        let (bounds, record, signal) = (bounds(), record(), signal());
        let now_us: u64 = kani::any();
        let read = if signal == Signal::Unrouted {
            Signal::Lost
        } else {
            signal
        };
        let plant = decide(&bounds, record, read, now_us);
        let rule = reference(&bounds, record, signal, now_us);
        kani::cover!(plant.1 == Some(Action::Open) && rule.1.is_none());
        let up = matches!(record.standing, Standing::Up { .. });
        assert!((plant != rule) == (signal == Signal::Unrouted && up));
    }
}
