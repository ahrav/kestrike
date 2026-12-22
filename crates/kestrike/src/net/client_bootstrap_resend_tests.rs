//! A client opens a session toward an owner that never answers and is polled at each time
//! `Client::next_deadline_us` names: it sends exactly 1 + `bootstrap_attempts` HELLO frames,
//! `bootstrap_retry_us` apart, then `Client::state` is `SessionState::Failed`, `next_deadline_us` is `None`
//! and no later poll sends a frame. A second test shows the count per accepted CHALLENGE: after a CHALLENGE
//! whose READY never arrives the CONFIRM goes out once and exactly `bootstrap_attempts` more bootstrap
//! frames follow before `Failed`. A third answers every frame: each bootstrap frame goes out once and the
//! session stays active. One microsecond before each deadline it follows, a history polls once more: that
//! poll sends nothing and leaves the send count, the state and the deadline, so each resend and the
//! opening's end wait for the whole interval.

use std::cell::RefCell;
use std::rc::Rc;

use crate::storage::{Crc32c, EngineBudget};

use super::auth::KeyRing;
use super::client::{Client, SessionState};
use super::datagram::{Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received};
use super::fetch::Releases;
use super::frame::{Direction, Header, Kind, encode, parse, seal};
use super::frame_tests::bootstrap_body;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner_tests::{ENDPOINT, PRINCIPALS, client_config, configured_client, entries, pool};
use super::packet::{PacketLease, PacketPool};
use super::serve::header;
use super::session::{Bootstrap, CONFIRM_REPEATS, Role, Sessions};

/// The interval between two bootstrap sends of the scenario's client, `bootstrap_retry_us` of its configuration.
fn retry_us() -> u64 {
    client_config(0).bootstrap_retry_us
}

/// The resend bound of the scenario's client, `bootstrap_attempts` of its configuration.
fn attempts() -> u32 {
    client_config(0).bootstrap_attempts
}

/// One poll of the client and what it left.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Poll {
    /// The time the poll ran at.
    now_us: u64,
    /// The datagrams the poll's report counts as received.
    received: u32,
    /// The frames the poll's report counts as sent.
    sent: u32,
    /// The kind of each frame the poll put on the link toward the owner, `None` for a datagram that does not parse. Empty for a poll that left its frames on the link for the owner.
    frames: Vec<Option<Kind>>,
    /// `Client::bootstrap_sent` after the poll.
    count: u64,
    /// `Client::state` after the poll.
    state: SessionState,
    /// `Client::next_deadline_us` after the poll.
    deadline_us: Option<u64>,
}

/// Polls `client` at `now_us`. With `take`, the frames the poll sent leave the link toward the owner and their kinds are recorded, as a path to an absent owner carries them nowhere; without it they stay on the link for the owner.
fn poll<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    net: &Rc<RefCell<Net<'m>>>,
    now_us: u64,
    take: bool,
) -> Poll {
    let report = client.poll(now_us);
    let mut frames = Vec::new();
    if take {
        let crc = Crc32c::detect();
        net.borrow_mut().retain(1, |bytes| {
            frames.push(
                parse(crc, bytes, false)
                    .ok()
                    .map(|frame| frame.header().kind),
            );
            false
        });
    }
    Poll {
        now_us,
        received: report.received,
        sent: report.sent,
        frames,
        count: client.bootstrap_sent(),
        state: client.state(),
        deadline_us: client.next_deadline_us(),
    }
}

/// Follows `first` with a poll at each time `Client::next_deadline_us` names, until it names none or `limit` polls are recorded. Ahead of each deadline later than the last poll it polls once more, one microsecond before the deadline. Every poll takes its frames off the link. Returns the polls at the deadlines, `first` leading them, and the polls one microsecond early.
fn follow_deadlines<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    net: &Rc<RefCell<Net<'m>>>,
    first: Poll,
    limit: usize,
) -> (Vec<Poll>, Vec<Poll>) {
    let mut polls = vec![first];
    let mut early = Vec::new();
    while polls.len() < limit {
        let last = &polls[polls.len() - 1];
        let Some(deadline_us) = last.deadline_us else {
            break;
        };
        if deadline_us > last.now_us {
            early.push(poll(client, net, deadline_us - 1, true));
        }
        let now_us = deadline_us.max(last.now_us);
        polls.push(poll(client, net, now_us, true));
    }
    (polls, early)
}

/// Four polls after `end_us`: three at the next retry intervals and one a thousand intervals later. Every poll takes its frames off the link.
fn poll_later<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    net: &Rc<RefCell<Net<'m>>>,
    end_us: u64,
) -> Vec<Poll> {
    [1, 2, 3, 1_000]
        .into_iter()
        .map(|intervals| poll(client, net, end_us + intervals * retry_us(), true))
        .collect()
}

/// A test owner that holds a key ring and a session table and answers bootstrap frames alone.
struct Owner {
    crc: Crc32c,
    ring: KeyRing,
    sessions: Sessions,
    pool: PacketPool<'static>,
    /// The kind of every authenticated frame the owner received, in arrival order.
    heard: Vec<Kind>,
    /// The kind of every frame the owner sent, in order.
    answered: Vec<Kind>,
}

impl Owner {
    /// # Errors
    ///
    /// The part that did not form.
    fn new() -> Result<Self, String> {
        let mut budget = EngineBudget::new(1 << 26);
        let ring = KeyRing::load(&PRINCIPALS[..1], &entries()[..1], 1, &mut budget)
            .map_err(|error| format!("the owner's key ring loads: {error:?}"))?;
        let sessions = Sessions::new(
            Role::Owner,
            [0x0A; 16],
            client_config(0).caps,
            1,
            &mut budget,
        )
        .map_err(|error| format!("the owner's session table forms: {error:?}"))?;
        Ok(Self {
            crc: Crc32c::detect(),
            ring,
            sessions,
            pool: pool(),
            heard: Vec::new(),
            answered: Vec::new(),
        })
    }

    /// One owner turn over `end`: takes the datagrams due, answers each HELLO with a CHALLENGE and, when `ready` holds, each CONFIRM with a READY.
    ///
    /// # Errors
    ///
    /// A reply that did not encode, tag or send.
    fn turn<'a>(&mut self, end: &mut LinkEnd<'a>, ready: bool) -> Result<(), String> {
        let mut leases: [Option<PacketLease<'_>>; 8] = std::array::from_fn(|_| None);
        let mut meta = [Received::default(); 8];
        let got = end
            .receive(&self.pool, &mut leases, &mut meta)
            .map_err(|error| format!("the owner's receive: {error:?}"))?;
        let mut replies = Vec::new();
        for (lease, meta) in leases.iter().zip(meta).take(got) {
            let (Some(lease), Some(peer)) = (lease, meta.peer) else {
                continue;
            };
            let Ok(frame) = parse(self.crc, lease.bytes(), meta.truncated) else {
                continue;
            };
            let Ok(frame) =
                self.ring
                    .authenticate(&frame, peer, ENDPOINT, Direction::ClientToOwner)
            else {
                continue;
            };
            let kind = frame.header().kind;
            self.heard.push(kind);
            match kind {
                Kind::Hello => replies.extend(self.sessions.on_hello(&frame).ok()),
                Kind::Confirm if ready => replies.extend(
                    self.sessions
                        .on_confirm(&frame)
                        .ok()
                        .map(|activation| activation.ready),
                ),
                _ => {}
            }
        }
        drop(leases);
        for reply in &replies {
            self.send(end, reply)?;
            self.answered.push(reply.kind);
        }
        Ok(())
    }

    /// Encodes, tags and sends bootstrap step `step` to the owner's one client.
    ///
    /// # Errors
    ///
    /// The part of the send that failed.
    fn send<'a>(&self, end: &mut LinkEnd<'a>, step: &Bootstrap) -> Result<(), String> {
        let body = bootstrap_body(step);
        let datagram_len =
            u32::try_from(body.len()).map_err(|_| String::from("a bootstrap body fits u32"))?;
        let header = Header {
            principal: PRINCIPALS[0],
            key_epoch: 1,
            owner_nonce: step.owner_nonce,
            client_nonce: step.client_nonce,
            sequence: step.sequence,
            epoch: step.epoch,
            datagram_len,
            ..header(step.kind, 0, [0; 32])
        };
        let payload: [&[u8]; 2] = [&body, &[]];
        let mut encoded = [0u8; HEADER_LEN];
        encode(self.crc, &header, payload, &mut encoded)
            .map_err(|error| format!("the owner's {:?} encodes: {error:?}", step.kind))?;
        let mut digest = [0; 16];
        let tag = self
            .ring
            .mac_input(
                PeerId(0),
                &encoded,
                payload,
                (ENDPOINT, Direction::OwnerToClient),
                &mut digest,
            )
            .and_then(|input| self.ring.tag(PeerId(0), &input))
            .ok_or_else(|| format!("the owner's {:?} is tagged", step.kind))?;
        seal(&mut encoded, tag);
        let sent = end
            .send(&[Outgoing {
                peer: PeerId(0),
                header: &encoded,
                payload: [Payload::Inline(payload[0]), Payload::Inline(payload[1])],
            }])
            .map_err(|error| format!("the owner's {:?} is sent: {error:?}", step.kind))?;
        if sent == 1 {
            Ok(())
        } else {
            Err(format!("the link takes the owner's {:?}", step.kind))
        }
    }
}

/// How the owner of one opening behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answers {
    /// The owner answers nothing.
    Nothing,
    /// The owner answers the HELLO with its CHALLENGE and nothing after it.
    Challenge,
    /// The owner answers the HELLO and the CONFIRM.
    Everything,
}

/// What one opening left, read after its client, owner and link ended.
#[derive(Debug)]
struct Outcome {
    /// The first step that did not form, or `None` when the history ran as written.
    unformed: Option<String>,
    /// The polls from the opening's HELLO up to the owner's last answer. Each left its frames on the link for the owner.
    answered: Vec<Poll>,
    /// The polls an owner that stopped answering leaves the opening: the last poll an answer reached, or the opening's first poll when the owner answers nothing, and then one poll at each time `Client::next_deadline_us` names.
    alone: Vec<Poll>,
    /// One poll a microsecond before each poll of `alone` after the first, in order.
    early: Vec<Poll>,
    /// Four polls after the last of `alone`.
    later: Vec<Poll>,
    /// The kind of every frame the owner received.
    heard: Vec<Kind>,
    /// The kind of every frame the owner sent.
    replies: Vec<Kind>,
}

/// The polls a history may take before it stops following the client's deadlines: the polls of an opening that spends its resends, and as many again.
fn poll_limit() -> usize {
    2 * (attempts() as usize + 2)
}

/// One opening at time 0 toward an owner that gives `answers`, 100 microseconds per link turn while the owner answers and then one poll per deadline the client names.
fn history<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    owner: &mut Owner,
    owner_end: &mut LinkEnd<'m>,
    net: &Rc<RefCell<Net<'m>>>,
    answers: Answers,
    outcome: &mut Outcome,
) -> Result<(), String> {
    client.session(0);
    let wanted = match answers {
        Answers::Nothing => 0,
        Answers::Challenge => 1,
        Answers::Everything => 2,
    };
    let mut last = poll(client, net, 0, wanted == 0);
    let mut turn = 0;
    // The CHALLENGE and the READY each reach the client in a poll that received one datagram. The turns stay below one retry interval, so no resend is due while the owner answers.
    let mut reached = 0;
    while reached < wanted {
        outcome.answered.push(last);
        turn += 1;
        if turn * 100 >= retry_us() {
            return Err(format!(
                "the owner's answers reach the client before a resend is due: {reached} of {wanted} did"
            ));
        }
        net.borrow_mut().advance(turn);
        owner.turn(owner_end, answers == Answers::Everything)?;
        // The poll that takes the owner's last answer is the first of the polls the owner leaves alone, so its frames leave the link.
        let takes_last = reached + 1 == wanted && net.borrow().receivable(0) > 0;
        last = poll(client, net, turn * 100, takes_last);
        reached += usize::from(last.received > 0);
    }
    (outcome.alone, outcome.early) = follow_deadlines(client, net, last, poll_limit());
    let end_us = outcome.alone[outcome.alone.len() - 1].now_us;
    outcome.later = poll_later(client, net, end_us);
    Ok(())
}

/// Runs one opening toward an owner that gives `answers`. The client, the owner and the link end before the outcome is returned, so a test judges values and no fixture is alive when an assertion fails.
fn run(answers: Answers) -> Outcome {
    let mut outcome = Outcome {
        unformed: None,
        answered: Vec::new(),
        alone: Vec::new(),
        early: Vec::new(),
        later: Vec::new(),
        heard: Vec::new(),
        replies: Vec::new(),
    };
    let client_pool = pool();
    let releases = match Releases::new(4, &mut EngineBudget::new(1 << 20)) {
        Ok(releases) => releases,
        Err(error) => {
            outcome.unformed = Some(format!("the client's release board forms: {error:?}"));
            return outcome;
        }
    };
    let mut owner = match Owner::new() {
        Ok(owner) => owner,
        Err(unformed) => {
            outcome.unformed = Some(unformed);
            return outcome;
        }
    };
    let (client_end, mut owner_end, net) = network(64, 8384, 2122, [Faults::default(); 2]);
    let mut client = configured_client(
        0,
        client_config(0),
        &client_pool,
        &releases,
        client_end,
        Box::default(),
        |nonce| {
            *nonce = [0xC1; 16];
            Ok(())
        },
        super::client_tests::routes(),
    );
    outcome.unformed = history(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        answers,
        &mut outcome,
    )
    .err();
    outcome.heard = std::mem::take(&mut owner.heard);
    outcome.replies = std::mem::take(&mut owner.answered);
    outcome
}

#[unit_fixture]
/// The poll at `now_us` of an opening under way: it received nothing, sent the one frame `kind`, raised the send count to `count`, and the next send is due one retry interval later.
fn resend(now_us: u64, kind: Kind, count: u64) -> Poll {
    Poll {
        now_us,
        received: 0,
        sent: 1,
        frames: vec![Some(kind)],
        count,
        state: SessionState::Opening,
        deadline_us: Some(now_us + retry_us()),
    }
}

#[unit_fixture]
/// The poll one microsecond before the deadline that `before` named, where `before` is a poll of an opening under way: it received and sent nothing and left the send count, the state and the deadline as `before` left them.
fn early(before: &Poll) -> Poll {
    Poll {
        now_us: before.now_us + retry_us() - 1,
        received: 0,
        sent: 0,
        frames: Vec::new(),
        count: before.count,
        state: SessionState::Opening,
        deadline_us: Some(before.now_us + retry_us()),
    }
}

#[unit_fixture]
/// The frames the polls of `polls` put on the link, in order.
fn frames(polls: &[Poll]) -> Vec<Option<Kind>> {
    polls
        .iter()
        .flat_map(|poll| poll.frames.iter().copied())
        .collect()
}

/// The frames the reports of `polls` count as sent.
fn sent(polls: &[Poll]) -> u32 {
    polls.iter().map(|poll| poll.sent).sum()
}

#[unit_fixture]
/// Judges the end of an opening whose owner stopped answering at `from_us`: the poll one retry interval after the last resend sends nothing and leaves the opening `Failed` with no deadline, and no later poll sends a frame.
fn judge_the_end(outcome: &Outcome, from_us: u64) {
    let end_us = from_us + (u64::from(attempts()) + 1) * retry_us();
    let last = &outcome.alone[outcome.alone.len() - 1];
    assert_eq!(
        (
            last.now_us,
            last.sent,
            last.frames.len(),
            last.state,
            last.deadline_us
        ),
        (end_us, 0, 0, SessionState::Failed, None),
        "an absent owner ends the opening Failed one retry interval after its last resend, with no \
         deadline left; the last poll was {last:?}"
    );
    assert_eq!(
        (sent(&outcome.later), frames(&outcome.later)),
        (0, Vec::new()),
        "a Failed opening sends no frame in a later poll: {:?}",
        outcome.later
    );
    assert!(
        outcome
            .later
            .iter()
            .all(|poll| poll.state == SessionState::Failed && poll.deadline_us.is_none()),
        "a Failed opening that no CHALLENGE reaches stays Failed and names no deadline: {:?}",
        outcome.later
    );
}

/// An opening toward an owner that never answers, polled at each time `Client::next_deadline_us` names, sends its HELLO once and resends it `bootstrap_attempts` times, `bootstrap_retry_us` apart. The poll one interval after the last resend sends nothing and ends the opening `Failed` with no deadline, and no later poll sends a frame.
#[test]
fn an_opening_no_owner_answers_sends_its_hello_once_more_than_its_resends_and_fails() {
    let outcome = run(Answers::Nothing);
    assert_eq!(
        outcome.unformed, None,
        "premise: the opening toward a silent owner runs as written"
    );
    assert_eq!(
        (&outcome.heard, &outcome.replies, outcome.answered.len()),
        (&Vec::new(), &Vec::new(), 0),
        "premise: the owner hears and answers nothing"
    );
    assert!(
        !outcome.alone.is_empty() && outcome.later.len() == 4,
        "premise: the opening was polled"
    );
    let sends = u64::from(attempts()) + 1;
    let hellos = frames(&outcome.alone);
    assert_eq!(
        (hellos.len() as u64, sent(&outcome.alone)),
        (sends, attempts() + 1),
        "the client resends its bootstrap frame at most bootstrap_attempts times per opening, so an \
         unanswered opening puts 1 + bootstrap_attempts frames on the link; it sent {hellos:?}"
    );
    assert!(
        hellos.iter().all(|kind| *kind == Some(Kind::Hello)),
        "every bootstrap frame of an opening that no CHALLENGE reached is a HELLO: {hellos:?}"
    );
    let expected: Vec<Poll> = (0..sends)
        .map(|nth| resend(nth * retry_us(), Kind::Hello, nth + 1))
        .collect();
    assert_eq!(
        outcome.alone[..outcome.alone.len() - 1],
        expected[..],
        "the client resends its bootstrap frame after bootstrap_retry_us: one HELLO per poll, each \
         poll one interval after the one before"
    );
    assert_eq!(
        outcome.early,
        expected.iter().map(early).collect::<Vec<Poll>>(),
        "a poll one microsecond before a deadline sends nothing and leaves the opening under way, the \
         one before the last deadline included: the last resend gets its whole interval"
    );
    judge_the_end(&outcome, 0);
}

/// An opening whose owner answers the HELLO with a CHALLENGE and then stops. The poll that accepts the CHALLENGE sends its CONFIRM once and restarts the count, and exactly `bootstrap_attempts` more bootstrap frames follow, `bootstrap_retry_us` apart: the CONFIRM repeated `CONFIRM_REPEATS` times and then fresh HELLOs. The poll one interval after the last of them ends the opening `Failed`.
#[test]
fn an_accepted_challenge_gets_its_confirm_and_as_many_resends_before_the_opening_fails() {
    let outcome = run(Answers::Challenge);
    assert_eq!(
        outcome.unformed, None,
        "premise: the opening that stops after its CHALLENGE runs as written"
    );
    assert_eq!(
        (&outcome.heard, &outcome.replies),
        (&vec![Kind::Hello], &vec![Kind::Challenge]),
        "premise: the owner hears the opening's HELLO alone and answers it with one CHALLENGE"
    );
    assert!(
        !outcome.alone.is_empty() && outcome.later.len() == 4,
        "premise: the opening was polled after its CHALLENGE"
    );
    assert_eq!(
        (
            sent(&outcome.answered),
            outcome
                .answered
                .iter()
                .map(|poll| poll.received)
                .sum::<u32>()
        ),
        (1, 0),
        "premise: before the CHALLENGE arrives the client sent its HELLO once and received nothing: {:?}",
        outcome.answered
    );
    let accepted = &outcome.alone[0];
    assert!(
        accepted.received == 1 && accepted.now_us < retry_us(),
        "premise: the CHALLENGE reaches the client before a resend of its HELLO is due: {accepted:?}"
    );
    assert_eq!(
        *accepted,
        resend(accepted.now_us, Kind::Confirm, 1).with_received(1),
        "the poll that accepts a CHALLENGE sends its CONFIRM once and counts it as the first send"
    );
    let resends = frames(&outcome.alone[1..]);
    assert_eq!(
        (resends.len() as u64, sent(&outcome.alone[1..])),
        (u64::from(attempts()), attempts()),
        "the client resends its bootstrap frame at most bootstrap_attempts times per accepted \
         CHALLENGE; after the CONFIRM it sent {resends:?}"
    );
    let expected: Vec<Poll> = (1..=u64::from(attempts()))
        .map(|nth| {
            let kind = if nth <= u64::from(CONFIRM_REPEATS) {
                Kind::Confirm
            } else {
                Kind::Hello
            };
            resend(accepted.now_us + nth * retry_us(), kind, nth + 1)
        })
        .collect();
    assert_eq!(
        outcome.alone[1..outcome.alone.len() - 1],
        expected[..],
        "a resend repeats the pending handshake's CONFIRM up to CONFIRM_REPEATS times and then sends \
         a fresh HELLO, one frame per bootstrap_retry_us"
    );
    assert_eq!(
        outcome.early,
        std::iter::once(accepted)
            .chain(&expected)
            .map(early)
            .collect::<Vec<Poll>>(),
        "a poll one microsecond before a deadline sends nothing and leaves the opening under way, the \
         one before the last deadline included: the last resend gets its whole interval"
    );
    judge_the_end(&outcome, accepted.now_us);
}

/// The same opening without the fault: the owner answers the HELLO and the CONFIRM. The client sends each of the two frames once, becomes `Active`, and the polls that follow, past the time an unanswered opening would have failed, send nothing and leave it `Active`.
#[test]
fn an_answered_opening_sends_each_bootstrap_frame_once_and_stays_active() {
    let outcome = run(Answers::Everything);
    assert_eq!(
        outcome.unformed, None,
        "premise: the answered opening runs as written"
    );
    assert_eq!(
        (&outcome.heard, &outcome.replies),
        (
            &vec![Kind::Hello, Kind::Confirm],
            &vec![Kind::Challenge, Kind::Ready]
        ),
        "an opening the owner answers sends its HELLO and its CONFIRM once each"
    );
    let polls: Vec<&Poll> = outcome
        .answered
        .iter()
        .chain(&outcome.alone)
        .chain(&outcome.later)
        .collect();
    assert_eq!(
        polls.iter().map(|poll| poll.sent).sum::<u32>(),
        2,
        "an answered opening resends nothing: {polls:?}"
    );
    assert!(
        outcome
            .alone
            .iter()
            .chain(&outcome.later)
            .all(|poll| poll.state == SessionState::Active && poll.deadline_us.is_none()),
        "an opening whose READY arrived is Active and names no bootstrap deadline: {:?} {:?}",
        outcome.alone,
        outcome.later
    );
    assert_eq!(
        (
            outcome.alone.len(),
            outcome.early.len(),
            outcome.later.len()
        ),
        (1, 0, 4),
        "premise: the READY's poll names no deadline, and four polls follow it"
    );
}

impl Poll {
    #[unit_fixture]
    /// This poll with `received` datagrams.
    fn with_received(mut self, received: u32) -> Self {
        self.received = received;
        self
    }
}
