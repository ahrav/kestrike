//! Each case inspects the headers `UploadCore::poll` and `UploadCore::data` stage for the client namespace.

use crate::storage::owner_fixture::arena;
use crate::storage::{CacheVersion, EngineBudget};

use super::client_namespace::ClientRequests;
use super::datagram::PeerId;
use super::fetch::Releases;
use super::frame::{Header, Kind, PUT_AHEAD, Status};
use super::geometry::FRAGMENT_LEN;
use super::memory::sources;
use super::owner_tests::{key, payload};
use super::requests::{RequestId, RequestTable};
use super::serve::{Manifest, header, manifest_header};
use super::session::{Admitted, Caps};
use super::upload::{PrepareRefused, SupplyRefused, UploadConfig, UploadCore, UploadOutcome};

const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 1,
    caps: Caps {
        slots: 4,
        window: 4,
    },
};
const RETRY_US: u64 = 1_000;
const TTL_MS: u32 = 60_000;
const LEN: u32 = 1000;
const SERIAL: u64 = 5;

/// A staged frame's kind, flags, allocation, grant, offset and count.
type Staged = (Kind, u8, u64, u32, u64, u32);

struct Bench<'c, 'a> {
    core: &'c mut UploadCore<'a>,
    requests: &'c mut ClientRequests<'a>,
    id: RequestId,
    object: Vec<u8>,
}

impl Bench<'_, '_> {
    fn round(&mut self, now_us: u64, budget: usize) -> (Vec<Staged>, Vec<Staged>) {
        let read = |header: &Header| {
            (
                header.kind,
                header.flags,
                header.allocation,
                header.grant,
                header.offset,
                header.count,
            )
        };
        self.core.tick(self.requests, now_us, &0);
        let mut control = Vec::new();
        self.core.poll(self.requests, now_us, budget, |_, header| {
            control.push(read(&header));
            true
        });
        if !control.is_empty() {
            self.core
                .handed(self.requests, (SESSION.peer, self.wire()), true, true);
        }
        let mut data = Vec::new();
        self.core.data(self.requests, 8, |_, header, _, _| {
            data.push(read(&header));
            true
        });
        (control, data)
    }

    fn wire(&self) -> u64 {
        self.requests.upload(self.id).unwrap().wire()
    }

    /// The kinds of the control frames that one poll at `now_us` stages with room for `budget`. The poll tells the core nothing of what a send call did with them.
    fn offered(&mut self, now_us: u64, budget: usize) -> Vec<Kind> {
        let mut kinds = Vec::new();
        self.core.poll(self.requests, now_us, budget, |_, header| {
            kinds.push(header.kind);
            true
        });
        kinds
    }

    /// Tells the core that a send call carried the upload's staged control frame and whether the transport took it, as the client's send batch tells it of each such frame.
    fn carried(&mut self, taken: bool) {
        let wire = self.wire();
        self.core
            .handed(self.requests, (SESSION.peer, wire), true, taken);
    }

    fn lengths(&mut self) -> Result<(), PrepareRefused> {
        self.core.prepare(self.requests, self.id, 0, LEN, TTL_MS)
    }

    fn fragment(&mut self) -> Result<usize, SupplyRefused> {
        self.core.supply(self.requests, self.id, 0, &self.object)
    }

    fn reply(&mut self, kind: Kind, now_us: u64, edit: impl FnOnce(&mut Header)) -> bool {
        let manifest = Manifest {
            allocation: SERIAL,
            metadata_len: 0,
            body_len: LEN,
        };
        let mut reply = match kind {
            Kind::PutAuthority | Kind::PutError => Header {
                allocation: SERIAL,
                ..header(kind, self.wire(), key(6))
            },
            _ => manifest_header(kind, self.wire(), key(6), &manifest),
        };
        edit(&mut reply);
        self.core.receive(self.requests, SESSION, &reply, now_us)
    }

    fn outcome(&self) -> Option<UploadOutcome> {
        self.core.outcome(self.requests, self.id)
    }
}

fn bench(put_ahead: u16, body: impl FnOnce(Bench<'_, '_>)) {
    bench_over(4, put_ahead, body);
}

fn bench_over(slots: u32, put_ahead: u16, body: impl FnOnce(Bench<'_, '_>)) {
    bench_stated(slots, (put_ahead, 0), body);
}

fn stated((put_ahead, cut_ahead): (u16, u16)) -> Header {
    Header {
        put_ahead,
        cut_ahead,
        ..header(Kind::Ready, 0, [0; 32])
    }
}

fn bench_stated(slots: u32, words: (u16, u16), body: impl FnOnce(Bench<'_, '_>)) {
    let shared = arena(slots);
    let mut budget = EngineBudget::new(1 << 20);
    let slots = sources(&shared, slots, &mut budget).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let config = UploadConfig {
        retry_us: RETRY_US,
        attempts: 3,
    };
    let mut core = UploadCore::new(config, slots, &mut requests, &mut budget).unwrap();
    core.owner_takes(SESSION, &stated(words));
    let id = core
        .put(
            &mut requests,
            SESSION,
            key(6),
            CacheVersion(0),
            0,
            1_000_000,
        )
        .unwrap();
    body(Bench {
        core: &mut core,
        requests: &mut requests,
        id,
        object: payload(LEN as usize, 71),
    });
}

const BEGIN: Staged = (Kind::PutBegin, 0, 0, 0, 0, 0);
const PREPARE_AHEAD: Staged = (Kind::PutPrepare, PUT_AHEAD, 0, 1, 0, 1);
const PREPARE_NAMED: Staged = (Kind::PutPrepare, 0, SERIAL, 1, 0, 1);
const DATA_AHEAD: Staged = (Kind::PutData, PUT_AHEAD, 0, 0, 0, 1);
const DATA_NAMED: Staged = (Kind::PutData, 0, SERIAL, 0, 0, 1);

#[test]
fn begin_prepare_and_fragment_leave_in_one_round() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        assert_eq!(
            bench.round(0, 8),
            (vec![BEGIN, PREPARE_AHEAD], vec![DATA_AHEAD])
        );
        assert_eq!(bench.round(RETRY_US - 1, 8), (vec![], vec![]));
        assert_eq!(
            bench.round(RETRY_US, 8),
            (vec![BEGIN, PREPARE_AHEAD], vec![DATA_AHEAD]),
            "a retry sends the three frames"
        );
    });
}

#[test]
fn a_round_with_room_for_one_frame_sends_begin_and_the_next_sends_prepare() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.round(0, 1).0, [BEGIN]);
        assert_eq!(bench.round(0, 1).0, [PREPARE_AHEAD]);
        assert_eq!(bench.round(0, 1).0, []);
    });
}

/// A cancelled upload stages one PUT CANCEL each time it is due, also where its BEGIN led a PREPARE. An upload whose lengths are given ahead of its AUTHORITY stages its BEGIN and its PREPARE in one poll, the BEGIN ahead, and a pair that the transport left untaken or that a retry makes due leaves in that order again. A cancel leaves the upload one frame, its PUT CANCEL. In the first row a send call carries the pair and the transport takes neither frame; the upload is then cancelled, and a poll with room for eight frames stages one CANCEL. The second row is the same with room for one frame: the first poll stages the CANCEL, which the transport takes, and the second poll stages nothing. In the third row the transport takes the pair, and the upload is cancelled: one poll stages the CANCEL, the poll one microsecond ahead of the retry time stages nothing, and the poll behind the tick at the retry time stages the CANCEL once more.
///
/// The case rejects a core that stages a second frame behind a CANCEL as it does behind a BEGIN that leads its PREPARE. That core stages two CANCELs in the first row, one in each poll of the second, and two at the retry of the third.
#[test]
fn a_cancelled_upload_whose_begin_led_its_prepare_stages_one_cancel_each_time_it_is_due() {
    // What each poll behind the cancel staged, a poll being its time and its room. The transport takes both frames of the pair or neither, and each frame behind the cancel.
    let cancelled = |taken: bool, polls: &[(u64, usize)]| {
        let mut staged = Vec::new();
        bench(1, |mut bench| {
            assert_eq!(bench.lengths(), Ok(()));
            assert_eq!(
                bench.offered(0, 8),
                [Kind::PutBegin, Kind::PutPrepare],
                "premise: the BEGIN leads its PREPARE"
            );
            bench.carried(taken);
            bench.carried(taken);
            bench.core.cancel(bench.requests, bench.id);
            for &(now_us, room) in polls {
                bench.core.tick(bench.requests, now_us, &0);
                let kinds = bench.offered(now_us, room);
                kinds.iter().for_each(|_| bench.carried(true));
                staged.push(kinds);
            }
        });
        staged
    };
    let cancel = || vec![Kind::PutCancel];
    assert_eq!(
        [
            cancelled(false, &[(0, 8)]),
            cancelled(false, &[(0, 1), (0, 1)]),
            cancelled(true, &[(0, 8), (RETRY_US - 1, 8), (RETRY_US, 8)]),
        ],
        [
            vec![cancel()],
            vec![cancel(), vec![]],
            vec![cancel(), vec![], cancel()],
        ],
        "an untaken pair and room for eight, an untaken pair and room for one, a taken pair and the retry"
    );
}

#[test]
fn a_session_that_takes_none_and_an_object_of_two_fragments_wait_for_authority() {
    bench(0, |mut bench| {
        assert_eq!(bench.lengths(), Err(PrepareRefused::Phase));
        assert_eq!(bench.fragment(), Err(SupplyRefused::NotReady));
        assert_eq!(bench.round(0, 8), (vec![BEGIN], vec![]));
        assert!(bench.reply(Kind::PutAuthority, 10, |_| {}));
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Err(SupplyRefused::NotReady));
        let named = (Kind::PutPrepare, 0, SERIAL, 0, 0, 1);
        assert_eq!(bench.round(10, 8), (vec![named], vec![]));
    });
    bench(1, |mut bench| {
        let two = bench
            .core
            .prepare(bench.requests, bench.id, 0, 8193, TTL_MS);
        assert_eq!(two, Err(PrepareRefused::Phase));
        assert_eq!(bench.round(0, 8), (vec![BEGIN], vec![]));
    });
    bench(1, |mut bench| {
        let later = Admitted {
            epoch: SESSION.epoch + 1,
            ..SESSION
        };
        bench.core.owner_takes(later, &stated((0, 0)));
        assert_eq!(bench.lengths(), Err(PrepareRefused::Phase));
    });
}

#[test]
fn lengths_given_behind_the_authority_leave_under_the_serial_and_the_fragment_ahead_of_its_ready() {
    bench(1, |mut bench| {
        assert_eq!(bench.round(0, 8), (vec![BEGIN], vec![]));
        assert!(bench.reply(Kind::PutAuthority, 10, |_| {}));
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        assert_eq!(bench.round(10, 8), (vec![PREPARE_NAMED], vec![DATA_AHEAD]));
        assert!(bench.reply(Kind::PutReady, 20, |ready| ready.grant = 1));
        assert_eq!(bench.round(20, 8), (vec![], vec![DATA_NAMED]));
    });
}

#[test]
fn an_authority_behind_the_three_frames_names_the_serial_of_the_next_prepare() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        bench.round(0, 8);
        assert!(bench.reply(Kind::PutAuthority, 10, |_| {}));
        assert_eq!(bench.round(10, 8), (vec![], vec![]));
        assert_eq!(
            bench.round(RETRY_US, 8),
            (vec![PREPARE_NAMED], vec![]),
            "the PREPARE goes again alone"
        );
    });
}

#[test]
fn a_ready_with_the_flag_keeps_the_fragment_and_one_without_it_sends_it_again_at_once() {
    let ready = |flags: u8| {
        move |header: &mut Header| {
            header.flags = flags;
            header.grant = 1;
        }
    };
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        bench.round(0, 8);
        assert!(bench.reply(Kind::PutReady, 10, ready(PUT_AHEAD)));
        assert_eq!(bench.round(10, 8), (vec![], vec![]));
        assert!(bench.reply(Kind::PutAck, 20, |ack| ack.index = 1));
        assert!(bench.reply(Kind::PutResult, 30, |_| {}));
        assert_eq!(bench.outcome(), Some(UploadOutcome::Published));
    });
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        bench.round(0, 8);
        assert!(bench.reply(Kind::PutReady, 10, ready(0)));
        assert_eq!(UploadCore::sends(bench.requests, bench.id), Some(0));
        assert_eq!(bench.round(10, 8), (vec![], vec![DATA_NAMED]));
        assert_eq!(bench.round(10, 8), (vec![], vec![]));
        assert!(bench.reply(Kind::PutAck, 20, |ack| ack.index = 1));
        assert!(bench.reply(Kind::PutResult, 30, |_| {}));
        assert_eq!(bench.outcome(), Some(UploadOutcome::Published));
    });
}

#[test]
fn the_last_free_slot_takes_a_fragment_behind_its_ready_alone() {
    bench(1, |mut bench| {
        let mut waiting = Vec::new();
        for _ in 0..3 {
            assert_eq!(bench.lengths(), Ok(()));
            assert_eq!(bench.fragment(), Ok(LEN as usize));
            waiting.push(bench.id);
            let put = (SESSION, key(6), CacheVersion(0));
            bench.id = (bench.core)
                .put(bench.requests, put.0, put.1, put.2, 0, 1_000_000)
                .unwrap();
        }
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Err(SupplyRefused::Slots));
        bench.round(0, 8);
        assert!(bench.reply(Kind::PutAuthority, 10, |_| {}));
        assert_eq!(bench.fragment(), Err(SupplyRefused::Slots));
        assert!(bench.reply(Kind::PutReady, 20, |header| {
            header.flags = PUT_AHEAD;
            header.grant = 1;
        }));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        assert_eq!(bench.round(20, 8), (vec![], vec![DATA_NAMED]));
        assert!(bench.reply(Kind::PutAck, 30, |ack| ack.index = 1));
        assert!(bench.reply(Kind::PutResult, 40, |_| {}));
        assert_eq!(bench.outcome(), Some(UploadOutcome::Published));
        for id in waiting {
            assert_eq!(bench.core.outcome(bench.requests, id), None);
        }
    });
}

#[test]
fn a_client_of_three_slots_makes_the_exchange_of_a_session_that_takes_none_ahead() {
    let exchange = |slots: u32, put_ahead: u16| {
        let mut seen = Vec::new();
        bench_over(slots, put_ahead, |mut bench| {
            let replies = [Kind::PutAuthority, Kind::PutReady, Kind::PutAck];
            for (now_us, reply) in (0..).step_by(10).zip(replies) {
                let taken = (bench.lengths(), bench.fragment());
                seen.push((taken, bench.round(now_us, 8)));
                assert!(bench.reply(reply, now_us + 5, |header| {
                    header.grant = u32::from(reply == Kind::PutReady);
                    header.index = u32::from(reply == Kind::PutAck);
                }));
            }
        });
        seen
    };
    let behind = exchange(4, 0);
    assert_eq!(behind[2].1, (vec![], vec![DATA_NAMED]), "{behind:?}");
    assert_eq!(exchange(3, 1), behind);
    assert_ne!(exchange(4, 1), behind);
}

#[test]
fn a_ready_of_another_cut_is_dropped() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        bench.round(0, 8);
        let taken = bench.reply(Kind::PutReady, 10, |header| {
            header.grant = 1;
            header.offset = 7192;
        });
        assert!(!taken);
        assert_eq!(
            bench.round(RETRY_US, 8),
            (vec![BEGIN, PREPARE_AHEAD], vec![DATA_AHEAD])
        );
    });
}

#[test]
fn a_refused_begin_ends_the_upload_and_frees_its_fragment() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        bench.round(0, 8);
        let refused = bench.reply(Kind::PutError, 10, |header| {
            header.allocation = 0;
            header.status = Status::RequestPressure as u16;
        });
        assert!(refused);
        assert_eq!(
            bench.outcome(),
            Some(UploadOutcome::Failed(Status::RequestPressure))
        );
        let held = bench.core.slots().iter().filter_map(|slot| slot.piece());
        assert_eq!(held.count(), 0);
    });
}

#[test]
fn a_result_behind_the_three_frames_publishes_and_one_ahead_of_the_fragment_is_dropped() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert!(!bench.reply(Kind::PutResult, 5, |_| {}), "no fragment sent");
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        bench.round(0, 8);
        assert!(bench.reply(Kind::PutResult, 10, |_| {}));
        assert_eq!(bench.outcome(), Some(UploadOutcome::Published));
    });
}

const BOTH: u16 = 1 << 8 | 1;
const TWO: u32 = 8192 + 1000;
const PREPARE_TWO: Staged = (Kind::PutPrepare, PUT_AHEAD, 0, 0, 0, 2);

#[test]
fn a_body_of_two_fragments_sends_its_prepare_with_its_begin_and_no_fragment_ahead_of_the_ready() {
    bench(BOTH, |mut bench| {
        let (core, requests, id) = (&mut *bench.core, &mut *bench.requests, bench.id);
        assert_eq!(core.prepare(requests, id, 0, TWO, TTL_MS), Ok(()));
        let piece = payload(8192, 72);
        assert_eq!(
            core.supply(requests, id, 0, &piece),
            Err(SupplyRefused::NotReady),
            "the cut is the READY's to name"
        );
        assert_eq!(bench.round(0, 8), (vec![BEGIN, PREPARE_TWO], vec![]));
        assert_eq!(bench.round(RETRY_US - 1, 8), (vec![], vec![]));
        assert_eq!(
            bench.round(RETRY_US, 8),
            (vec![BEGIN, PREPARE_TWO], vec![]),
            "a retry sends the two headers"
        );
        assert!(bench.reply(Kind::PutAuthority, RETRY_US + 10, |_| {}));
        let named = (Kind::PutPrepare, 0, SERIAL, 0, 0, 2);
        assert_eq!(
            bench.round(2 * RETRY_US + 10, 8),
            (vec![named], vec![]),
            "behind the AUTHORITY the PREPARE goes again under the serial"
        );
    });
}

#[test]
fn a_ready_ahead_of_the_authority_names_the_serial_and_a_lent_cut_for_a_body_of_two_fragments() {
    const CUT: u64 = 120;
    bench(BOTH, |mut bench| {
        let (core, requests, id) = (&mut *bench.core, &mut *bench.requests, bench.id);
        assert_eq!(core.prepare(requests, id, 0, TWO, TTL_MS), Ok(()));
        bench.round(0, 8);
        let taken = bench.reply(Kind::PutReady, 10, |header| {
            header.body_len = TWO;
            header.total = u64::from(TWO);
            header.count = 2;
            header.grant = 2;
            header.offset = CUT;
        });
        assert!(taken, "no fragment went ahead, so the READY's cut stands");
        let (core, requests, id) = (&mut *bench.core, &mut *bench.requests, bench.id);
        let first = FRAGMENT_LEN - CUT as u32;
        assert_eq!(core.first(requests, id), Some(first));
        let object = payload(TWO as usize, 73);
        let (head, rest) = object.split_at(first as usize);
        assert_eq!(core.supply(requests, id, 0, head), Ok(head.len()));
        assert_eq!(core.supply(requests, id, 1, rest), Ok(rest.len()));
        let cut = CUT << 48;
        let data = |start: u64| (Kind::PutData, 0, SERIAL, 0, cut | start, 2);
        assert_eq!(
            bench.round(10, 8),
            (vec![], vec![data(0), data(u64::from(first))])
        );
        let named = (Kind::PutPrepare, 0, SERIAL, 0, 0, 2);
        assert_eq!(
            bench.round(10 + RETRY_US, 8),
            (vec![named], vec![data(0), data(u64::from(first))]),
            "a PREPARE with no fragment ahead names no cut"
        );
    });
}

#[test]
fn a_body_of_two_fragments_waits_for_authority_where_the_ready_states_no_word_for_it() {
    for stated in [1, 2, 1 << 8, 2 << 8] {
        bench(stated, |mut bench| {
            let (core, requests, id) = (&mut *bench.core, &mut *bench.requests, bench.id);
            assert_eq!(
                core.prepare(requests, id, 0, TWO, TTL_MS),
                Err(PrepareRefused::Phase),
                "stated {stated:#x}"
            );
            assert_eq!(bench.round(0, 8), (vec![BEGIN], vec![]));
        });
    }
    for stated in [1 << 8, 2 << 8] {
        bench(stated, |mut bench| {
            assert_eq!(
                bench.lengths(),
                Err(PrepareRefused::Phase),
                "stated {stated:#x}: a word of another form sends no fragment ahead"
            );
        });
    }
}

const LENT: u16 = 4 << 13 | 112;
const SIXTEEN: u16 = 16 << 8 | 1;
const BODY: usize = 20_000;
const FIRST: usize = 8_068;

impl Bench<'_, '_> {
    fn sized(&mut self, len: usize) -> Result<(), PrepareRefused> {
        self.object = payload(len, 74);
        self.core
            .prepare(self.requests, self.id, 0, len as u32, TTL_MS)
    }

    fn supplied(&mut self, first: usize) -> usize {
        let len = self.object.len();
        let mut start = 0;
        for index in 0.. {
            let end = (first + index as usize * 8_192).min(len);
            let piece = &self.object[start..end];
            if start == len || (self.core.supply(self.requests, self.id, index, piece)).is_err() {
                return index as usize;
            }
            start = end;
        }
        unreachable!("the body ends")
    }

    fn answers(&mut self, kind: Kind, now_us: u64, edit: impl FnOnce(&mut Header)) -> bool {
        let len = self.object.len() as u64;
        self.reply(kind, now_us, |header| {
            if kind != Kind::PutAuthority {
                (header.body_len, header.total) = (len as u32, len);
            }
            edit(header);
        })
    }
}

fn lengths_of(flags: u8, serial: u64, grant: u32, first: usize, count: u32) -> Staged {
    let short = (8_192 - first) as u64;
    (Kind::PutPrepare, flags, serial, grant, short, count)
}

fn data_of(flags: u8, serial: u64, first: usize, starts: &[u64], count: u32) -> Vec<Staged> {
    let cut = (8_192 - first as u64) << 48;
    let data = |start: &u64| (Kind::PutData, flags, serial, 0, cut | start, count);
    starts.iter().map(data).collect()
}

#[test]
fn a_larger_body_goes_ahead_as_far_as_the_ready_s_count_and_in_the_cut_that_the_ready_states() {
    let whole = [0, 8_192, 16_384];
    let lent = [0, 8_068, 16_260];
    for (words, ahead, first, starts) in [
        ((0, 0), None, 8_192, &whole[..0]),
        ((1, 0), None, 8_192, &whole[..0]),
        ((BOTH, 0), Some(0), 8_192, &whole[..0]),
        ((BOTH, LENT), Some(0), 8_192, &whole[..0]),
        ((2 << 8 | 1, 0), Some(2), 8_192, &whole[..2]),
        ((2 << 8 | 1, LENT), Some(2), FIRST, &lent[..2]),
        ((SIXTEEN, 0), Some(3), 8_192, &whole[..]),
        ((SIXTEEN, LENT), Some(3), FIRST, &lent[..]),
        ((16 << 8, LENT), None, 8_192, &whole[..0]),
        ((16 << 8 | 2, LENT), Some(3), FIRST, &lent[..]),
        ((SIXTEEN, 7 << 13 | 8_191), Some(0), 8_192, &whole[..0]),
    ] {
        bench_stated(8, words, |mut bench| {
            let sent = bench.sized(BODY);
            let Some(ahead) = ahead else {
                assert_eq!(sent, Err(PrepareRefused::Phase), "{words:?}");
                assert_eq!(bench.round(0, 8), (vec![BEGIN], vec![]), "{words:?}");
                return;
            };
            assert_eq!(sent, Ok(()), "{words:?}");
            let supplied = bench.supplied(first);
            assert_eq!(supplied, ahead as usize, "{words:?}");
            assert_eq!(
                bench.round(0, 8),
                (
                    vec![BEGIN, lengths_of(PUT_AHEAD, 0, ahead, first, 3)],
                    data_of(PUT_AHEAD, 0, first, starts, 3)
                ),
                "{words:?}"
            );
            assert_eq!(bench.round(10, 8), (vec![], vec![]), "{words:?}");
        });
    }
}

#[test]
fn an_unanswered_window_goes_again_whole_and_behind_the_authority_its_prepare_goes_alone() {
    let ahead = lengths_of(PUT_AHEAD, 0, 3, FIRST, 3);
    let data = data_of(PUT_AHEAD, 0, FIRST, &[0, 8_068, 16_260], 3);
    bench_stated(8, (SIXTEEN, LENT), |mut bench| {
        assert_eq!((bench.sized(BODY), bench.supplied(FIRST)), (Ok(()), 3));
        assert_eq!(bench.round(0, 8), (vec![BEGIN, ahead], data.clone()));
        assert_eq!(bench.round(RETRY_US - 1, 8), (vec![], vec![]));
        assert_eq!(bench.round(RETRY_US, 8), (vec![BEGIN, ahead], data));
        assert!(bench.answers(Kind::PutAuthority, RETRY_US + 10, |_| {}));
        assert_eq!(bench.round(2 * RETRY_US - 1, 8), (vec![], vec![]));
        let named = lengths_of(0, SERIAL, 3, FIRST, 3);
        assert_eq!(bench.round(2 * RETRY_US, 8), (vec![named], vec![]));
    });
}

#[test]
fn a_ready_with_the_flag_keeps_a_window_and_one_without_it_sends_the_window_again_in_the_same_cut()
{
    let ready = |flags: u8, short: u64| {
        move |header: &mut Header| {
            (header.flags, header.count) = (flags, 3);
            (header.grant, header.offset) = (3, short);
        }
    };
    for (flags, again) in [(PUT_AHEAD, vec![]), (0, vec![0, 8_068, 16_260])] {
        bench_stated(8, (SIXTEEN, LENT), |mut bench| {
            assert_eq!((bench.sized(BODY), bench.supplied(FIRST)), (Ok(()), 3));
            bench.round(0, 8);
            assert!(!bench.answers(Kind::PutReady, 10, ready(flags, 0)));
            assert!(!bench.answers(Kind::PutReady, 10, ready(flags, 125)));
            assert_eq!(bench.round(10, 8), (vec![], vec![]), "another cut");
            assert!(bench.answers(Kind::PutReady, 20, ready(flags, 124)));
            assert_eq!(
                bench.round(20, 8),
                (vec![], data_of(0, SERIAL, FIRST, &again, 3))
            );
            assert!(bench.answers(Kind::PutAck, 30, |ack| {
                (ack.index, ack.count, ack.grant) = (3, 3, 3);
            }));
            assert!(bench.answers(Kind::PutResult, 40, |_| {}));
            assert_eq!(bench.outcome(), Some(UploadOutcome::Published));
        });
    }
}

#[test]
fn a_window_ahead_stops_at_the_session_s_window_and_at_half_of_the_source_slots() {
    const LARGE: usize = 5 * 8_192;
    const HEAD: usize = 8_192 - 132;
    let starts: Vec<u64> = (0..6)
        .map(|at: u64| at.saturating_sub(1) * 8_192 + HEAD as u64 * u64::from(at > 0))
        .collect();
    for (slots, sent) in [
        (3, None),
        (4, Some(2)),
        (7, Some(3)),
        (8, Some(4)),
        (12, Some(4)),
    ] {
        bench_stated(slots, (SIXTEEN, LENT), |mut bench| {
            assert_eq!(bench.sized(LARGE), Ok(()));
            bench.supplied(HEAD);
            let (control, data) = bench.round(0, 8);
            let Some(sent) = sent else {
                let alone = lengths_of(PUT_AHEAD, 0, 0, 8_192, 5);
                assert_eq!((control, data), (vec![BEGIN, alone], vec![]));
                return;
            };
            assert_eq!(
                control,
                [BEGIN, lengths_of(PUT_AHEAD, 0, sent, HEAD, 6)],
                "{slots} slots: half of them, and the session's window of 4"
            );
            assert_eq!(
                data,
                data_of(PUT_AHEAD, 0, HEAD, &starts[..sent as usize], 6),
                "{slots} slots"
            );
        });
    }
}

#[test]
fn windows_ahead_hold_half_of_the_source_slots_and_start_none_beside_an_upload_that_waits() {
    bench_stated(12, (SIXTEEN, LENT), |mut bench| {
        let mut ahead = Vec::new();
        let mut ids = vec![bench.id];
        for name in 7..10 {
            let named = (key(name), CacheVersion(0));
            let begun = (bench.core).put(bench.requests, SESSION, named.0, named.1, 0, 1_000_000);
            ids.push(begun.unwrap());
        }
        for id in &ids[..2] {
            bench.id = *id;
            assert_eq!(bench.sized(5 * 8_192), Ok(()));
            ahead.push(bench.supplied(8_192 - 132));
        }
        assert_eq!(
            ahead,
            [4, 2],
            "the windows of two uploads hold six of twelve slots"
        );
        bench.id = ids[0];
        assert!(bench.answers(Kind::PutAuthority, 10, |_| {}));
        bench.round(10, 8);
        bench.id = ids[2];
        assert_eq!(bench.sized(5 * 8_192), Ok(()));
        assert_eq!(
            bench.supplied(8_192),
            0,
            "one upload waits behind its AUTHORITY"
        );
        bench.id = ids[0];
        assert!(bench.answers(Kind::PutReady, 20, |header| {
            (header.flags, header.offset) = (PUT_AHEAD, 132);
            (header.count, header.grant) = (6, 4);
        }));
        bench.id = ids[3];
        assert_eq!(bench.sized(5 * 8_192), Ok(()));
        assert_eq!(bench.supplied(8_192 - 132), 4, "none waits");
    });
}

#[test]
fn each_activation_writes_the_owner_s_words_anew_under_an_epoch_that_it_repeats() {
    let takes = |words: [(u16, u16); 2]| {
        let mut sent = (Vec::new(), Vec::new());
        bench_stated(8, words[0], |mut bench| {
            bench.core.owner_takes(SESSION, &stated(words[1]));
            if bench.sized(BODY).is_ok() {
                bench.supplied(FIRST);
            }
            sent = bench.round(0, 8);
        });
        sent
    };
    let (none, window) = ((0, 0), (SIXTEEN, LENT));
    assert_eq!(takes([window, none]), (vec![BEGIN], vec![]));
    assert_eq!(takes([none, window]), takes([window, window]));
    assert_eq!(takes([none, window]).1.len(), 3);
}

#[test]
fn a_body_of_no_byte_waits_for_authority_under_every_word() {
    for words in [(1, 0), (BOTH, 0), (SIXTEEN, 0), (SIXTEEN, LENT)] {
        bench_stated(8, words, |mut bench| {
            assert_eq!(bench.sized(0), Err(PrepareRefused::Phase), "{words:?}");
            assert_eq!(bench.round(0, 8), (vec![BEGIN], vec![]));
            assert!(bench.answers(Kind::PutAuthority, 10, |_| {}));
            assert_eq!(bench.sized(0), Ok(()));
            let named = (Kind::PutPrepare, 0, SERIAL, 0, 0, 0);
            assert_eq!(bench.round(10, 8), (vec![named], vec![]), "{words:?}");
        });
    }
}
