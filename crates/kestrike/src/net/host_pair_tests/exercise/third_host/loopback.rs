//! The module's simulated owner for the cases of the third host: its link's client end in a case's own
//! hands, and that end behind sockets on the loopback address, so that the client's engine runs over the
//! kernel's socket against an owner that answers from eight source ports.
//!
//! Invariants:
//!
//! - RELAYED-WHOLE: the relay hands each datagram of the link to a socket, and each datagram its base
//!   port's socket took from the client to the link, whole and in order. It adds, drops and changes none.
//! - OWNER'S-PORTS: a datagram of the owner leaves from the source port that the owner's burst logic
//!   gives its header, for a resend count that the relay cycles from 0 to 7, always to the client's one
//!   port. Every port of the eight therefore carries datagrams, as a real owner's do by the request's
//!   slot, the fragment and the resend.

use std::net::{SocketAddr, SocketAddrV4, UdpSocket};

use super::plain::{filled, sim_line, stored};
use super::udp::{KernelUdp, LOOPBACK, at, consecutive};
use super::*;
use crate::native::port_offset;
use crate::net::{Outgoing, PacketLease, Payload, PeerId, Received};

/// What a case over the simulated owner holds for a client of its own: the client's end of the link,
/// the client's receive pool, its release board and a PUT's sources, and a second pool for a relay.
pub(super) struct Ends<'m> {
    pub(super) end: LinkEnd<'m>,
    pub(super) view: &'m PacketPool<'m>,
    pub(super) releases: &'m Releases,
    pub(super) sources: Box<[SourceSlot<'m>]>,
    pub(super) spare: &'m PacketPool<'m>,
}

/// Runs `body` over the module's simulated owner, whose volume holds `objects` ahead of its start, with
/// the link's client end of peer `peer` of its two peers, the second of which alone holds PUT
/// permission, and the pump that turns the owner. The body makes its own client, or none.
pub(super) fn owned(
    peer: usize,
    objects: &[([u8; 32], usize, &[u8])],
    body: impl for<'m> FnOnce(Ends<'m>, &mut Simulated<'_, '_, '_, '_, '_>),
) {
    let storage = heap_storage_with_metadata_on(SIM_PAYLOAD, BODY_CAP, PUT_METADATA);
    let buffers = arena_on(TestPlatform::heap(4096), 16, 8);
    let sourced = arena_on(TestPlatform::heap(4096), SOURCES, 1);
    let (receive, client_pool, spare) = (pool(), pool(), pool());
    let mut budget = EngineBudget::new(1 << 20);
    let releases = Releases::new(4, &mut budget).unwrap();
    let faults = [Faults::default(); 2];
    let first = network(64, 8400, SESSION, faults);
    let second = network(64, 8400, SESSION + 1, faults);
    let ends = vec![first.1, second.1];
    let (mut owner, control) = start(&storage, &buffers, &receive, objects, ends);
    let sources = crate::net::memory::sources(&sourced, SOURCES, &mut budget).unwrap();
    let (end, net) = [(first.0, first.2), (second.0, second.2)]
        .into_iter()
        .nth(peer)
        .expect("one of the owner's two peers");
    let mut pump = Simulated {
        owner: &mut owner,
        control: &control,
        net,
        held: 0,
        turn: 0,
        quiet: QuietDrains::default(),
        corpus: Corpus::new(),
    };
    let ends = Ends {
        end,
        view: &client_pool,
        releases: &releases,
        sources,
        spare: &spare,
    };
    body(ends, &mut pump);
}

/// The principal and the key of peer `peer` of the simulated owner, as a carried key file gives a
/// client's.
pub(super) fn who(peer: usize) -> (u32, [u8; crate::net::KEY_LEN]) {
    let entry = entries()[peer];
    let key = entry.key.try_into().expect("a key of the ring's length");
    (entry.principal, key)
}

/// The simulated owner's side of the loopback address: the link's client end, and a socket on each of
/// the owner's eight source ports and on the port behind them.
pub(super) struct Relay<'m> {
    end: LinkEnd<'m>,
    pool: &'m PacketPool<'m>,
    /// The owner's ports from its base port: the eight it sends from, and the ninth, from which a case
    /// sends what no owner does.
    pub(super) ports: Vec<UdpSocket>,
    /// The client's address and port, to which the owner sends; while a case has named none, the relay
    /// hands nothing on.
    pub(super) client: Option<SocketAddr>,
    /// The datagrams of the client that the base port took and handed to the link.
    pub(super) heard: u64,
    /// The datagrams that left from each of the eight ports.
    pub(super) left: [u64; FLOWS as usize],
    passed: u64,
    taken: Vec<u8>,
}

impl<'m> Relay<'m> {
    /// A relay of `end`, whose link leads to the simulated owner, on nine consecutive ports of `address`,
    /// with no client yet. `pool` holds the buffers it takes the link's datagrams in.
    pub(super) fn on(
        address: std::net::Ipv4Addr,
        end: LinkEnd<'m>,
        pool: &'m PacketPool<'m>,
    ) -> Self {
        let ports = consecutive(address, FLOWS as u16 + 1);
        (ports[0].set_nonblocking(true)).expect("the base port's socket takes the mode");
        Self {
            end,
            pool,
            ports,
            client: None,
            heard: 0,
            left: [0; FLOWS as usize],
            passed: 0,
            taken: vec![0; 1 << 16],
        }
    }

    /// The owner's address and base port, to which a client sends.
    pub(super) fn owner(&self) -> SocketAddrV4 {
        at(&self.ports[0])
    }

    /// Hands on what stands on either side: each datagram the link holds for the client leaves from one
    /// of the owner's eight ports, and each datagram the client sent to the base port goes to the link.
    pub(super) fn pass(&mut self) {
        let Some(client) = self.client else {
            return;
        };
        let mut into: [Option<PacketLease<'_>>; 16] = std::array::from_fn(|_| None);
        let mut meta = [Received::default(); 16];
        let count = (self.end.receive(self.pool, &mut into, &mut meta)).unwrap_or(0);
        for lease in into[..count].iter().flatten() {
            let resend = (self.passed % u64::from(FLOWS)) as u8;
            let port = usize::from(port_offset(lease.bytes(), resend, FLOWS as u16));
            (self.ports[port].send_to(lease.bytes(), client)).expect("the owner's port sends");
            self.left[port] += 1;
            self.passed += 1;
        }
        drop(into);
        while let Ok((len, from)) = self.ports[0].recv_from(&mut self.taken) {
            if from != client {
                continue;
            }
            let whole = Outgoing {
                peer: PeerId(0),
                header: &self.taken[..len],
                payload: [Payload::EMPTY; 2],
            };
            assert_eq!(
                self.end.send(&[whole]),
                Ok(1),
                "the link takes the client's datagram"
            );
            self.heard += 1;
        }
    }
    /// Drops what the client sent to the base port and what the link holds for the client: what a
    /// silent owner neither takes nor sends.
    pub(super) fn dropped(&mut self) {
        while self.ports[0].recv_from(&mut self.taken).is_ok() {}
        let mut into: [Option<PacketLease<'_>>; 16] = std::array::from_fn(|_| None);
        let mut meta = [Received::default(); 16];
        while (self.end.receive(self.pool, &mut into, &mut meta)).unwrap_or(0) > 0 {
            into.iter_mut().for_each(|lease| *lease = None);
        }
    }
}

/// The pump of a client over the kernel's socket against the simulated owner behind a relay: one turn
/// is one of the simulated owner's, with the relay's pass on both sides of the client's poll, so a
/// datagram of either side is handed on inside the turn that sent it.
pub(super) struct Relayed<'p, 'o, 's, 'a, 'r, 'n, 'm> {
    pub(super) owner: &'p mut Simulated<'o, 's, 'a, 'r, 'n>,
    pub(super) relay: Relay<'m>,
    /// Whether the owner is silent. While it is, it takes no turn, the relay drops what the client sends
    /// and hands nothing on, and the simulated clock alone moves.
    pub(super) silent: &'p std::cell::Cell<bool>,
}

impl<'m, D: Datagrams<'m>> Pump<'m, D> for Relayed<'_, '_, '_, '_, '_, '_, 'm> {
    fn now_us(&self) -> u64 {
        self.owner.turn * TURN_US
    }

    fn turn(&mut self, client: &mut Client<'m, D>) {
        let now = self.owner.turn * TURN_US;
        if self.silent.get() {
            let _ = client.poll(now);
            self.relay.dropped();
            self.owner.turn += 1;
            return;
        }
        let relay = &mut self.relay;
        self.owner.owner_turn(Actor::Client(0), || {
            relay.pass();
            let _ = client.poll(now);
            relay.pass();
        });
    }

    fn idle(&mut self, quiet_us: u64) {
        for _ in 0..quiet_us / TURN_US {
            let net = Rc::clone(&self.owner.net);
            self.owner
                .owner_turn(Actor::Harness(0), || net.borrow_mut().clear(CLIENT_SIDE));
        }
    }
}

impl Relayed<'_, '_, '_, '_, '_, '_, '_> {
    /// One turn of this owner beside a client that another pump polls: the relay hands on what stands on
    /// either side, and the owner takes its turn, unless it is silent.
    fn beside(&mut self) {
        if self.silent.get() {
            self.relay.dropped();
            self.owner.turn += 1;
            return;
        }
        let relay = &mut self.relay;
        self.owner.owner_turn(Actor::Harness(0), || relay.pass());
    }
}

/// The pump of a client that asks two owners in turn: each turn is one of the owner the pump polls the
/// client under and one of the other owner beside it, so both owners' clocks move together.
struct Paired<'b, S> {
    asked: S,
    beside: &'b mut dyn FnMut(),
}

impl<'m, S: Pump<'m, KernelUdp>> Pump<'m, KernelUdp> for Paired<'_, S> {
    fn now_us(&self) -> u64 {
        self.asked.now_us()
    }

    fn turn(&mut self, client: &mut Client<'m, KernelUdp>) {
        self.asked.turn(client);
        (self.beside)();
    }

    fn idle(&mut self, quiet_us: u64) {
        self.asked.idle(quiet_us);
    }
}

/// A socket on the loopback address toward `owners`, at a port the kernel chose, with its address.
pub(super) fn client_of(owners: &[SocketAddrV4]) -> (KernelUdp, SocketAddr) {
    let listen = SocketAddrV4::new(LOOPBACK, 0);
    let udp = KernelUdp::bound(listen, owners, FLOWS as u16).expect("a socket");
    let local = udp.local().expect("the socket's address");
    (udp, local)
}

/// The tagged lines of `out` in their order: each tag with its object, or with its words as text where
/// they are no object. Each line stands behind an empty one, as a tag that opens a line does.
pub(super) fn tagged(out: &[u8]) -> Vec<(String, Value)> {
    let text = std::str::from_utf8(out).expect("lines of text");
    let mut lines = text.split('\n');
    let mut tagged = Vec::new();
    while let Some(ahead) = lines.next() {
        let Some(line) = lines.next().filter(|line| !line.is_empty()) else {
            break;
        };
        assert_eq!(ahead, "", "a line feed stands ahead of the tag of {line}");
        let (tag, words) = line.split_once(' ').expect("a tag and its words");
        let object =
            serde_json::from_str(words).unwrap_or_else(|_| Value::String(words.to_owned()));
        tagged.push((tag.to_owned(), object));
    }
    tagged
}

/// The tags of `lines` in their order.
pub(super) fn tags(lines: &[(String, Value)]) -> Vec<&str> {
    lines.iter().map(|(tag, _)| tag.as_str()).collect()
}

/// A fill and a check run over the kernel's socket against the simulated owner behind the relay, with
/// the words and the rules they have over a bound card. The fill publishes three objects of three
/// fragments, so a frame of 8,400 bytes leaves whole, and its `PATH` line says so of the way out alone.
/// The check, in the sibling's arm, reads each key with its bytes over a datagram of a whole DATA frame,
/// and prints its `PATH` line, which says so of the way home alone, then the `UNREACHABLE` line, whose
/// former owner is `null`, and the `RESULT` line of the check's own result, in that order. Every line
/// names the tenure of the session that answered. Each of the owner's eight ports carried datagrams, so
/// a socket that took the base port's alone would have opened no session or read no object.
#[test]
fn a_fill_and_a_check_pass_over_the_socket_against_an_owner_that_answers_from_eight_ports() {
    let load = load_of(0, 3);
    let (silent, line) = (std::cell::Cell::new(false), sim_line());
    owned(1, &[], |ends, pump| {
        let mut relay = Relay::on(LOOPBACK, ends.end, ends.spare);
        let (udp, client) = client_of(&[relay.owner()]);
        relay.client = Some(client);
        let owner = relay.owner().to_string();
        let mut pump = Relayed {
            owner: pump,
            relay,
            silent: &silent,
        };
        let (mut out, mut kept) = (Vec::new(), Vec::new());
        let room = (ends.view, ends.releases);
        let signal: fn() -> &'static str = || "SIGTERM";
        let words = (&load, who(1));
        let waits = (SIM_WAIT_US, 0);
        let (passed, udp) = fill_over(
            udp,
            (room.0, room.1, ends.sources),
            &mut pump,
            words,
            waits,
            (|| false, signal),
            (&mut out, &mut kept),
        )
        .unwrap();
        assert!(passed, "{kept:?}");
        assert_eq!(
            kept.last().map(String::as_str),
            Some("fill: every pass published")
        );
        let path = json!({
            "case": "fill", "role": "serving", "owner": owner, "tenure": "1.2",
            "out": "whole", "home": "unshown", "longest_out": 8400,
            "longest_home": udp.carried(0).longest_home, "cut": 0, "aside": 0,
            "other_sources": 0, "unsent_bytes": null,
        });
        assert_eq!(tagged(&out), [("PATH".to_owned(), path)]);
        assert!(
            udp.carried(0).longest_home < DATA_WHOLE,
            "a PUT brings no whole frame home"
        );
        out.clear();
        let asking = Asking {
            arm: Arm::Sibling,
            place: Some(Place::Ahead),
        };
        let words = (&load, &asking, SIM_WAIT_US);
        let carried = (who(1), line.as_ref());
        let (found, udp) =
            check_over(udp, room, &mut pump, words, carried, &mut out, &mut kept).unwrap();
        assert_eq!((found.ok, found.reason_code.as_str()), (true, SIM_WORDS));
        let lines = tagged(&out);
        assert_eq!(tags(&lines), ["PATH", "UNREACHABLE", "RESULT"]);
        let path = json!({
            "case": "check", "role": "serving", "owner": owner, "tenure": "1.2",
            "out": "unshown", "home": "whole", "longest_out": 8400, "longest_home": DATA_WHOLE,
            "cut": 0, "aside": 0, "other_sources": 0, "unsent_bytes": null,
        });
        assert_eq!(lines[0].1, path);
        let unreachable = json!({
            "place": "ahead", "arm": "sibling", "keys": [0, 2], "former": null,
            "serving": {
                "owner": owner, "tenure": "1.2", "read": 3, "exact": 3, "missed": 0,
                "reason_code": SIM_WORDS,
            },
        });
        assert_eq!(lines[1].1, unreachable);
        assert_eq!(lines[2].1, result(&found));
        assert!(
            pump.relay.left.iter().all(|&left| left > 0),
            "{:?}",
            pump.relay.left
        );
        assert_eq!(unsent(&udp, 1), None);
    });
}

/// A check over the kernel's socket with two owners behind relays on two addresses, each of which holds
/// the three keys. In the sibling's arm the check asks nothing of the former owner: it passes, its lines
/// name the serving owner alone, and the former owner's base port took no datagram, though the socket
/// lists that owner. In the arm that asks the former owner, a check whose serving owner answered no
/// read, here for a carried line that does not read, asks the former owner nothing either, and its
/// counts stand at 0. In that arm, behind the serving owner's reads the check
/// asks it for each key, each is a hit, and the check fails as `check:former-hit`: the `UNREACHABLE`
/// line holds the three hits under the former owner's own session, beside the serving owner's reads
/// and its own reason, which passed, and a `PATH` line stands for each owner. With the former owner
/// silent the same arm passes: no session opens inside the deadline, each key is silence, and the line
/// says how long the owner was asked. A check that asked the former owner nothing in its arm would pass
/// the second run, and one that took the serving owner's datagrams for the former owner's would count
/// hits in the third.
#[test]
fn a_check_over_the_socket_asks_the_former_owner_in_its_arm_alone_and_fails_on_its_hit() {
    let load = load_of(0, 3);
    let held = filled(&load);
    let (answers, silent, line) = (
        std::cell::Cell::new(false),
        std::cell::Cell::new(false),
        sim_line(),
    );
    owned(1, &stored(&held), |serving, pump| {
        owned(1, &stored(&held), |former, former_pump| {
            let mut asked = Relay::on(LOOPBACK, serving.end, serving.spare);
            let mut other = Relay::on(udp::ELSEWHERE, former.end, former.spare);
            let owners = [asked.owner(), other.owner()];
            let (mut udp, client) = client_of(&owners);
            (asked.client, other.client) = (Some(client), Some(client));
            let mut other = Relayed {
                owner: former_pump,
                relay: other,
                silent: &silent,
            };
            let room = (serving.view, serving.releases);
            let carried = (who(1), line.as_ref());
            let asking = |arm| Asking {
                arm,
                place: Some(Place::Inside),
            };
            let deadline_us = 400_000;
            let former = Arm::Former {
                owner: *owners[1].ip(),
                deadline_us,
            };
            let passed = Checked {
                ok: true,
                open: Some("cold"),
                reason_code: SIM_WORDS.to_owned(),
                first_hit_us: None,
            };
            let mut heard = Vec::new();
            let runs = [
                (former, false, false),
                (Arm::Sibling, false, true),
                (former, false, true),
                (former, true, true),
            ];
            for (arm, quiet, reads) in runs {
                let carried = (carried.0, carried.1.filter(|_| reads));
                silent.set(quiet);
                udp.ask(0);
                let mut beside = || other.beside();
                let mut pump = Paired {
                    asked: Relayed {
                        owner: &mut *pump,
                        relay: asked,
                        silent: &answers,
                    },
                    beside: &mut beside,
                };
                let (mut out, mut kept) = (Vec::new(), Vec::new());
                let words = (&load, &asking(arm), SIM_WAIT_US);
                let (found, back) =
                    check_over(udp, room, &mut pump, words, carried, &mut out, &mut kept).unwrap();
                (udp, asked) = (back, pump.asked.relay);
                heard.push((other.relay.heard, found, tagged(&out)));
            }
            let [
                (unasked, unread, bare),
                (none, sibling, lone),
                (some, hit, both),
                (_, quiet, still),
            ] = &heard[..]
            else {
                panic!("four checks");
            };
            assert_eq!(
                (unread.reason_code.as_str(), *unasked),
                ("check:open-line", 0)
            );
            assert_eq!(tags(bare), ["PATH", "PATH", "UNREACHABLE", "RESULT"]);
            let idle = &bare[2].1["former"];
            assert_eq!(
                (&idle["asked"], &idle["opened"]),
                (&json!(0), &json!(false))
            );
            let same = |found: &Checked| Checked {
                first_hit_us: None,
                ..found.clone()
            };
            assert_eq!((same(sibling), *none), (passed.clone(), 0));
            assert_eq!(tags(lone), ["PATH", "UNREACHABLE", "RESULT"]);
            assert_eq!(lone[1].1["former"], Value::Null);
            assert!(
                *some > 0,
                "the former owner's base port took the arm's datagrams"
            );
            let failed = Checked::failed(Some("cold"), "former-hit", hit.first_hit_us);
            assert_eq!(*hit, failed);
            assert_eq!(tags(both), ["PATH", "PATH", "UNREACHABLE", "RESULT"]);
            let gave = json!({
                "owner": SocketAddrV4::new(*owners[1].ip(), OWNER_PORT).to_string(),
                "opened": true, "tenure": both[1].1["tenure"], "asked": 3, "hit": 3, "miss": 0,
                "refused": 0, "unrouted": 0, "silent": 0, "refused_by": [],
                "get_deadline_ms": 400, "asked_ms": both[2].1["former"]["asked_ms"],
                "tenure_moved": false,
            });
            assert_eq!(both[2].1["former"], gave);
            assert_eq!(both[2].1["serving"]["reason_code"], json!(SIM_WORDS));
            // The two owners stand at two tenures, and each part of the line names its own.
            let tenures = (
                &both[2].1["serving"]["tenure"],
                &both[2].1["former"]["tenure"],
            );
            assert!(
                tenures.0 == &json!("1.2") && tenures.1.is_string() && tenures.0 != tenures.1,
                "{tenures:?}"
            );
            let paths = (&both[1].1["role"], &both[1].1["owner"], &both[1].1["home"]);
            assert_eq!(
                paths,
                (
                    &json!("former"),
                    &json!(owners[1].to_string()),
                    &json!("whole")
                )
            );
            assert_eq!(both[3].1, result(&failed));
            assert_eq!(same(quiet), passed);
            let nothing = &still[2].1["former"];
            let counts = (
                &nothing["opened"],
                &nothing["asked"],
                &nothing["silent"],
                &nothing["hit"],
            );
            assert_eq!(counts, (&json!(false), &json!(3), &json!(3), &json!(0)));
            assert!(nothing["asked_ms"].as_u64() >= Some(400), "{nothing}");
            assert_eq!(still[1].1["home"], json!("unshown"));
        });
    });
}

/// A load runs over the kernel's socket against the simulated owner behind the relay. It prints
/// `INSTANT load` behind its first published PUT and ahead of every other line, goes on through a
/// silence of the owner, in which two PUTs draw no answer, and publishes again behind it; asked to
/// stop, it prints its `PATH` line and, last, its `LOAD` line, which is the tally's, with the times of
/// its PUTs counted from the origin it was given. A client that holds no PUT permission has every PUT
/// refused by the owner's status: its load prints no `INSTANT load`, since none was published, and its
/// lines say so of the path and of the counts.
#[test]
fn a_load_over_the_socket_prints_its_instant_behind_its_first_published_put_and_goes_on_through_a_silence()
 {
    const ORIGIN_NS: u64 = 5_000_000_000;
    let load = load_of(4, 2);
    for (peer, stop, quiet) in [(1, 5, 3..5), (0, 2, 0..0)] {
        let silent = std::cell::Cell::new(false);
        owned(peer, &[], |ends, pump| {
            let mut relay = Relay::on(LOOPBACK, ends.end, ends.spare);
            let (udp, client) = client_of(&[relay.owner()]);
            relay.client = Some(client);
            let mut pump = Relayed {
                owner: pump,
                relay,
                silent: &silent,
            };
            let readings = std::cell::Cell::new(0u32);
            let asked = || {
                readings.set(readings.get() + 1);
                silent.set(quiet.contains(&readings.get()));
                readings.get() > stop
            };
            let (mut out, mut kept) = (Vec::new(), Vec::new());
            let room = (ends.view, ends.releases);
            let (words, times) = ((&load, who(peer)), (SIM_WAIT_US, ORIGIN_NS));
            let (tally, udp) = load_over(
                udp,
                (room.0, room.1, ends.sources),
                &mut pump,
                words,
                times,
                asked,
                (&mut out, &mut kept),
            )
            .unwrap();
            let lines = tagged(&out);
            let counts = (tally.puts, tally.published, tally.refused, tally.unanswered);
            let stated = load_stated(udp.owner(0), &load, &tally, ORIGIN_NS);
            assert_eq!(
                lines.last(),
                Some(&("LOAD".to_owned(), stated.clone())),
                "peer {peer}"
            );
            if peer == 0 {
                assert_eq!(counts, (2, 0, 2, 0));
                assert_eq!(tags(&lines), ["PATH", "LOAD"]);
                assert_eq!(lines[0].1["out"], json!("unshown"));
                let denied = &stated["first_unpublished"]["outcome"];
                assert_eq!(denied, &json!("Failed(PermissionDenied)"));
                return;
            }
            assert_eq!((counts, tally.published_again), ((5, 3, 0, 2), 1));
            assert_eq!(tags(&lines), ["INSTANT", "PATH", "LOAD"]);
            assert!(
                out.starts_with(b"\nINSTANT load\n\nPATH "),
                "the instant's line is its two words"
            );
            let path = (
                &lines[1].1["case"],
                &lines[1].1["out"],
                &lines[1].1["longest_out"],
            );
            assert_eq!(path, (&json!("load"), &json!("whole"), &json!(8400)));
            let (last, first) = (&stated["last_published"], &stated["first_unpublished"]);
            assert_eq!(
                (&last["key"], &last["generation"], &last["tenure"]),
                (&json!(4), &json!(9), &json!("1.2"))
            );
            assert_eq!(
                (&first["key"], &first["generation"]),
                (&json!(4), &json!(8))
            );
            assert_eq!(stated["next_unpublished"], Value::Null);
            assert!(first["start_boot_ns"].as_u64() > Some(ORIGIN_NS), "{first}");
            assert!(
                first["end_boot_ns"].as_u64() < last["start_boot_ns"].as_u64(),
                "{stated}"
            );
        });
    }
}

/// A datagram that the kernel refuses as too long for the path fails its case with a line that names
/// the datagram's length and its owner, and the `PATH` line holds the length. A load over such a socket
/// starts no PUT: it ends at its next reading of the request, with nothing published, so the path's
/// fault is not counted as an owner's silence. The loopback address carries every frame, so the socket
/// is given a datagram longer than any IPv4 datagram, which the kernel refuses with the same error.
#[test]
fn a_datagram_the_path_does_not_carry_fails_its_case_with_a_line_that_names_its_length() {
    let load = load_of(4, 2);
    let silent = std::cell::Cell::new(false);
    owned(1, &[], |ends, pump| {
        let mut relay = Relay::on(LOOPBACK, ends.end, ends.spare);
        let (mut udp, client) = client_of(&[relay.owner()]);
        relay.client = Some(client);
        assert_eq!(unsent(&udp, 1), None);
        let long = vec![0u8; 66_000];
        let datagram = Outgoing {
            peer: PeerId(0),
            header: &long,
            payload: [Payload::EMPTY; 2],
        };
        assert!(udp.send(&[datagram]).is_err());
        let line = format!(
            "a datagram of 66000 bytes toward {} did not leave: the path carries no frame of that \
             length unfragmented, and the client sends no IP fragment",
            relay.owner()
        );
        assert_eq!(unsent(&udp, 1), Some(line));
        let mut pump = Relayed {
            owner: pump,
            relay,
            silent: &silent,
        };
        let readings = std::cell::Cell::new(0u32);
        let asked = || readings.replace(readings.get() + 1) >= 3;
        let (mut out, mut kept) = (Vec::new(), Vec::new());
        let room = (ends.view, ends.releases);
        let (words, times) = ((&load, who(1)), (SIM_WAIT_US, 0));
        let sources = ends.sources;
        let (tally, _) = load_over(
            udp,
            (room.0, room.1, sources),
            &mut pump,
            words,
            times,
            asked,
            (&mut out, &mut kept),
        )
        .unwrap();
        assert_eq!((tally.puts, readings.get()), (0, 1));
        let lines = tagged(&out);
        assert_eq!(tags(&lines), ["PATH", "LOAD"]);
        assert_eq!(lines[0].1["unsent_bytes"], json!(66_000));
    });
}
