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
    core.owner_takes(SESSION.epoch, put_ahead);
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
            (vec![BEGIN, PREPARE_AHEAD], vec![]),
            "a retry sends the two headers"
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
        bench.core.owner_takes(SESSION.epoch + 1, 0);
        assert_eq!(bench.lengths(), Err(PrepareRefused::Phase));
    });
}

#[test]
fn lengths_given_behind_the_authority_leave_with_the_fragment_under_the_serial() {
    bench(1, |mut bench| {
        assert_eq!(bench.round(0, 8), (vec![BEGIN], vec![]));
        assert!(bench.reply(Kind::PutAuthority, 10, |_| {}));
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        assert_eq!(bench.round(10, 8), (vec![PREPARE_NAMED], vec![DATA_NAMED]));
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
            (vec![BEGIN, PREPARE_AHEAD], vec![])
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
    });
}

#[test]
fn a_body_of_two_fragments_waits_for_authority_where_the_ready_states_no_word_for_it() {
    for stated in [1, 2, 1 << 8, 2 << 8 | 1, 2 << 8 | 2] {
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
    for stated in [1 << 8, 2 << 8 | 2] {
        bench(stated, |mut bench| {
            assert_eq!(
                bench.lengths(),
                Err(PrepareRefused::Phase),
                "stated {stated:#x}: a word of another form sends no fragment ahead"
            );
        });
    }
}
