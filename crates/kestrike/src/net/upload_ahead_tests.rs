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

/// The kinds of the control frames that a poll of `budget` stages at `now_us`, behind a tick there, with no report of the send batch: the case says what a call did with each.
fn staged(bench: &mut Bench<'_, '_>, now_us: u64, budget: usize) -> Vec<Kind> {
    bench.core.tick(bench.requests, now_us, &0);
    let mut kinds = Vec::new();
    bench
        .core
        .poll(bench.requests, now_us, budget, |_, header| {
            kinds.push(header.kind);
            true
        });
    kinds
}

/// The send batch's report of one staged control frame of the bench's upload: whether a call carried it, and whether the transport took or lost it.
fn told(bench: &mut Bench<'_, '_>, reached: bool, taken: bool) {
    let wire = bench.wire();
    let named = (SESSION.peer, wire);
    bench.core.handed(bench.requests, named, reached, taken);
}

/// A staging at time 0 that stood: the poll of `budget` stages the frames of `kinds`, and a call took each.
fn stood(bench: &mut Bench<'_, '_>, budget: usize, kinds: &[Kind]) {
    assert_eq!(staged(bench, 0, budget), kinds);
    for _ in kinds {
        told(bench, true, true);
    }
}

/// A control frame that no call carried leaves its upload as it stood ahead of the staging: the whole record with its count of sends, its lead, its retry time, its timer and its due mark, and the next poll stages the same frames again. Each row brings an upload to a staging, reads the upload, stages, reports each staged frame as carried by no call, and reads the upload again.
///
/// - `begin`: an upload's first BEGIN.
/// - `pair`: a BEGIN that leads its PREPARE, at the retry behind a first send that stood. The report names both frames, and in `pair, one report` the BEGIN alone, as where the PREPARE's header failed to tag.
/// - `cut`: the same BEGIN where the poll's budget ends behind it, so its PREPARE was not staged and the staging took no send.
/// - `cancel`: the PUT CANCEL of an upload cancelled behind a pair that stood.
///
/// The case rejects a put-back that keeps the retry time of the staging, in every row; one that gives a send back for each frame of a pair or for a BEGIN whose staging took none, which reads one send fewer in `pair` and `cut`; and one that sets the lead of a cancelled upload, in `cancel`.
#[test]
fn a_control_frame_that_no_call_carried_leaves_the_upload_as_it_stood_ahead_of_the_staging() {
    type Row = (&'static str, fn(&mut Bench<'_, '_>), usize, &'static [Kind]);
    let rows: [Row; 5] = [
        ("begin", |_| {}, 8, &[Kind::PutBegin]),
        (
            "pair",
            |bench| {
                assert_eq!(bench.lengths(), Ok(()));
                stood(bench, 8, &[Kind::PutBegin, Kind::PutPrepare]);
            },
            8,
            &[Kind::PutBegin, Kind::PutPrepare],
        ),
        (
            "pair, one report",
            |bench| {
                assert_eq!(bench.lengths(), Ok(()));
                stood(bench, 8, &[Kind::PutBegin, Kind::PutPrepare]);
            },
            8,
            &[Kind::PutBegin, Kind::PutPrepare],
        ),
        (
            "cut",
            |bench| {
                assert_eq!(bench.lengths(), Ok(()));
                stood(bench, 8, &[Kind::PutBegin, Kind::PutPrepare]);
            },
            1,
            &[Kind::PutBegin],
        ),
        (
            "cancel",
            |bench| {
                assert_eq!(bench.lengths(), Ok(()));
                stood(bench, 8, &[Kind::PutBegin, Kind::PutPrepare]);
                bench.core.cancel(bench.requests, bench.id);
            },
            8,
            &[Kind::PutCancel],
        ),
    ];
    for (row, reach, budget, kinds) in rows {
        bench(1, |mut bench| {
            reach(&mut bench);
            bench.core.tick(bench.requests, RETRY_US, &0);
            let before = bench.core.snapshot(bench.requests, bench.id);
            assert_eq!(staged(&mut bench, RETRY_US, budget), kinds, "{row}");
            let reports = if row == "pair, one report" {
                1
            } else {
                kinds.len()
            };
            for _ in 0..reports {
                told(&mut bench, false, false);
            }
            assert_eq!(
                bench.core.snapshot(bench.requests, bench.id),
                before,
                "{row}: the upload behind the staging that no call carried"
            );
            assert_eq!(
                staged(&mut bench, RETRY_US + 1, budget),
                kinds,
                "{row}: the next poll stages the same frames"
            );
        });
    }
}

/// The send batch's report of a staged control frame of the bench's upload that a call carried and lost: the transport failed the call that the frame led, or refused the call as recovery due.
fn lost(bench: &mut Bench<'_, '_>) {
    let wire = bench.wire();
    bench.core.lost(bench.requests, (SESSION.peer, wire));
}

/// A PREPARE that no call carried, behind a BEGIN that its call lost, waits with it for the upload's retry. The two are staged as a pair. The report says of the BEGIN that a call carried and lost it, and of the PREPARE that no call carried it: that is the pass whose call for the BEGIN the transport refused as recovery due. The staging then stands whole: one send is counted, no frame of the upload is staged ahead of the retry, and the retry stages the pair again. A cancel behind the report stages one PUT CANCEL.
///
/// The case rejects a put-back that makes the PREPARE due behind a fresh BEGIN: the next poll stages the pair at once, and a cancel there stages two PUT CANCELs. It rejects one that offers the PREPARE alone ahead of the retry, to an owner that the BEGIN never reached and that drops such a PREPARE.
#[test]
fn a_prepare_that_no_call_carried_waits_for_the_retry_with_the_begin_that_its_call_lost() {
    for cancels in [false, true] {
        bench(1, |mut bench| {
            assert_eq!(bench.lengths(), Ok(()));
            assert_eq!(staged(&mut bench, 0, 8), [Kind::PutBegin, Kind::PutPrepare]);
            lost(&mut bench);
            told(&mut bench, false, false);
            assert_eq!(UploadCore::sends(bench.requests, bench.id), Some(1));
            if cancels {
                bench.core.cancel(bench.requests, bench.id);
                assert_eq!(staged(&mut bench, 1, 8), [Kind::PutCancel]);
                return;
            }
            assert_eq!(staged(&mut bench, 1, 8), []);
            assert_eq!(staged(&mut bench, RETRY_US - 1, 8), []);
            assert_eq!(
                staged(&mut bench, RETRY_US, 8),
                [Kind::PutBegin, Kind::PutPrepare],
                "the retry stages the pair"
            );
        });
    }
}

/// Behind a call that took nothing, a pair is due again whole, its BEGIN ahead of its PREPARE, and gives back the one send that its staging took, once. A pair stood, and its retry stages it again, which takes the upload's second send. Each row reports the two frames and reads the count, which is one again, and the next staging, which is the pair.
///
/// - A call took the BEGIN, and the call for the PREPARE took nothing.
/// - One call carried both and took nothing.
/// - A call carried the BEGIN and took nothing, and no call carried the PREPARE.
///
/// The case rejects a put-back that gives a send back for each frame that was not taken, which reads no send in the second and third rows, and one that leaves the PREPARE to go alone behind a BEGIN that a call took.
#[test]
fn a_pair_that_a_call_left_is_due_again_whole_and_gives_its_one_send_back_once() {
    for reports in [
        [(true, true), (true, false)],
        [(true, false), (true, false)],
        [(true, false), (false, false)],
    ] {
        bench(1, |mut bench| {
            assert_eq!(bench.lengths(), Ok(()));
            stood(&mut bench, 8, &[Kind::PutBegin, Kind::PutPrepare]);
            assert_eq!(
                staged(&mut bench, RETRY_US, 8),
                [Kind::PutBegin, Kind::PutPrepare]
            );
            assert_eq!(UploadCore::sends(bench.requests, bench.id), Some(2));
            for (reached, taken) in reports {
                told(&mut bench, reached, taken);
            }
            assert_eq!(
                UploadCore::sends(bench.requests, bench.id),
                Some(1),
                "{reports:?}: one send went back"
            );
            assert_eq!(
                staged(&mut bench, RETRY_US + 1, 8),
                [Kind::PutBegin, Kind::PutPrepare],
                "{reports:?}: the pair is due again whole"
            );
            // A second full ring at the PREPARE, then a call that takes it: the count stands, then counts the one send, and the retry comes one interval behind it.
            told(&mut bench, true, true);
            told(&mut bench, true, false);
            assert_eq!(
                UploadCore::sends(bench.requests, bench.id),
                Some(1),
                "{reports:?}: two full rings in a row use no send"
            );
            assert_eq!(
                staged(&mut bench, RETRY_US + 2, 8),
                [Kind::PutBegin, Kind::PutPrepare]
            );
            told(&mut bench, true, true);
            told(&mut bench, true, true);
            assert_eq!(UploadCore::sends(bench.requests, bench.id), Some(2));
            assert_eq!(staged(&mut bench, 2 * RETRY_US + 1, 8), []);
            assert_eq!(
                staged(&mut bench, 2 * RETRY_US + 2, 8),
                [Kind::PutBegin, Kind::PutPrepare],
                "{reports:?}: the retry, one interval behind the pair that a call took"
            );
        });
    }
}

/// A PREPARE that went alone and that no call took goes again behind its BEGIN. A poll with room for one frame stages the BEGIN alone, and a call takes it; the next poll stages the PREPARE alone. The report says that a call carried it and took nothing, or that no call carried it. The staging's one send goes back, and the next poll stages the BEGIN again ahead of the PREPARE: a second BEGIN costs a datagram, and a PREPARE sent ahead that reaches an owner with no BEGIN is dropped there, which leaves the upload to its retry.
///
/// The case rejects a put-back that leaves the PREPARE to go alone a second time, and one that keeps the send of a staging that no call took.
#[test]
fn a_prepare_that_went_alone_and_that_no_call_took_goes_again_behind_its_begin() {
    for reached in [true, false] {
        bench(1, |mut bench| {
            assert_eq!(bench.lengths(), Ok(()));
            stood(&mut bench, 1, &[Kind::PutBegin]);
            assert_eq!(staged(&mut bench, 1, 8), [Kind::PutPrepare]);
            told(&mut bench, reached, false);
            assert_eq!(
                UploadCore::sends(bench.requests, bench.id),
                Some(0),
                "carried by a call: {reached}"
            );
            assert_eq!(
                staged(&mut bench, 2, 8),
                [Kind::PutBegin, Kind::PutPrepare],
                "carried by a call: {reached}"
            );
        });
    }
}

/// An AUTHORITY behind a BEGIN that a call took and a PREPARE of which the next call took nothing finds the PREPARE due: the staging's one send went back, and the poll behind the AUTHORITY stages the PREPARE alone, under the serial that the AUTHORITY named, with no wait for the upload's retry.
///
/// The case rejects a put-back that holds such a PREPARE back for the retry, as it does behind a BEGIN that its call lost: the poll behind the AUTHORITY then stages no frame, and an upload at its last send ends with no PREPARE under its serial.
#[test]
fn an_authority_behind_a_prepare_that_a_call_left_finds_it_due_and_names_its_serial() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(staged(&mut bench, 0, 8), [Kind::PutBegin, Kind::PutPrepare]);
        told(&mut bench, true, true);
        told(&mut bench, true, false);
        assert_eq!(UploadCore::sends(bench.requests, bench.id), Some(0));
        assert!(bench.reply(Kind::PutAuthority, 10, |_| {}));
        assert_eq!(
            bench.round(10, 8),
            (vec![PREPARE_NAMED], vec![]),
            "the PREPARE goes alone under the serial, at the poll behind the AUTHORITY"
        );
        assert_eq!(UploadCore::sends(bench.requests, bench.id), Some(1));
    });
}

/// A BEGIN that the poll's budget cut from its PREPARE, and that its call lost, waits for the upload's retry with its PREPARE and counts as the staging's one send. A poll with room for one frame stages the BEGIN alone. The report says that a call carried and lost it. No PREPARE is staged behind it ahead of the retry: an owner that no BEGIN reached drops a PREPARE sent ahead, which would spend a send for nothing. The retry stages the pair. Where the transport took the BEGIN, the next poll stages the PREPARE alone, as before, and where no call carried it, the next poll stages the BEGIN again.
///
/// The case rejects a report that reads a lost BEGIN as one that the transport took, whose next poll stages the PREPARE alone.
#[test]
fn a_begin_cut_from_its_prepare_that_its_call_lost_waits_for_the_retry_as_a_pair() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(staged(&mut bench, 0, 1), [Kind::PutBegin]);
        lost(&mut bench);
        assert_eq!(
            UploadCore::sends(bench.requests, bench.id),
            Some(1),
            "the lost BEGIN is the staging's one send"
        );
        assert_eq!(staged(&mut bench, 1, 8), [], "no PREPARE alone");
        assert_eq!(staged(&mut bench, RETRY_US - 1, 8), []);
        assert_eq!(
            staged(&mut bench, RETRY_US, 8),
            [Kind::PutBegin, Kind::PutPrepare],
            "the retry stages the pair"
        );
        told(&mut bench, true, true);
        told(&mut bench, true, true);
        assert_eq!(
            UploadCore::sends(bench.requests, bench.id),
            Some(2),
            "the lost BEGIN and the pair of the retry: each send counted once"
        );
    });
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(staged(&mut bench, 0, 1), [Kind::PutBegin]);
        told(&mut bench, true, true);
        assert_eq!(UploadCore::sends(bench.requests, bench.id), Some(0));
        assert_eq!(
            staged(&mut bench, 1, 8),
            [Kind::PutPrepare],
            "behind a BEGIN that the transport took, the PREPARE alone"
        );
    });
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(staged(&mut bench, 0, 1), [Kind::PutBegin]);
        told(&mut bench, false, false);
        assert_eq!(
            staged(&mut bench, 1, 1),
            [Kind::PutBegin],
            "a BEGIN that no call carried is staged again"
        );
    });
}

/// A call that loses a PREPARE behind a BEGIN that a call took takes nothing back from the BEGIN: the upload stays handed and not due, the staging's one send stands, counted once, and the retry stages the pair one interval behind the staging. The report says of the PREPARE that a call carried and lost it: the transport failed that call, or refused it as recovery due.
///
/// - The pair was staged whole, a call took the BEGIN, and the next call lost the PREPARE.
/// - The poll's budget cut the two apart, a call took the BEGIN, and the next poll's call lost the PREPARE, which went alone: the PREPARE's staging counted the send.
///
/// The case rejects a report that reads the lost PREPARE as the lost BEGIN of a cut pair and counts a second send, and one that puts the pair back as behind a call that took nothing.
#[test]
fn a_call_that_loses_the_prepare_takes_nothing_back_from_the_begin_that_a_call_took() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(staged(&mut bench, 0, 8), [Kind::PutBegin, Kind::PutPrepare]);
        told(&mut bench, true, true);
        lost(&mut bench);
        assert_eq!(UploadCore::sends(bench.requests, bench.id), Some(1));
        assert_eq!(staged(&mut bench, 1, 8), []);
        assert_eq!(staged(&mut bench, RETRY_US - 1, 8), []);
        assert_eq!(
            staged(&mut bench, RETRY_US, 8),
            [Kind::PutBegin, Kind::PutPrepare],
            "the pair staged whole: the retry stages the pair"
        );
    });
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(staged(&mut bench, 0, 1), [Kind::PutBegin]);
        told(&mut bench, true, true);
        assert_eq!(staged(&mut bench, 1, 8), [Kind::PutPrepare]);
        lost(&mut bench);
        assert_eq!(
            UploadCore::sends(bench.requests, bench.id),
            Some(1),
            "the PREPARE's staging counted the one send"
        );
        assert_eq!(staged(&mut bench, 2, 8), []);
        assert_eq!(staged(&mut bench, RETRY_US, 8), []);
        assert_eq!(
            staged(&mut bench, RETRY_US + 1, 8),
            [Kind::PutBegin, Kind::PutPrepare],
            "the pair cut apart: the retry, one interval behind the PREPARE, stages the pair"
        );
    });
}

/// A fragment sent ahead whose first send no call took does not count as sent: a RESULT that arrives ahead of the owner's READY is dropped while the fragment's one staging stands unsent, as it is for a fragment that was never staged, and publishes once a send of the fragment stood.
///
/// The case rejects a report that leaves the count of a first send that no call took, which publishes on a RESULT that no conforming owner could send.
#[test]
fn a_result_is_dropped_while_the_first_send_of_a_fragment_ahead_stands_unsent() {
    bench(1, |mut bench| {
        assert_eq!(bench.lengths(), Ok(()));
        assert_eq!(bench.fragment(), Ok(LEN as usize));
        stood(&mut bench, 8, &[Kind::PutBegin, Kind::PutPrepare]);
        let mut slots = Vec::new();
        let stage = |bench: &mut Bench<'_, '_>, slots: &mut Vec<u16>| {
            bench.core.data(bench.requests, 8, |_, _, slot, _| {
                slots.push(slot);
                true
            })
        };
        assert_eq!(stage(&mut bench, &mut slots), 1, "the fragment is staged");
        bench.core.unsent(bench.requests, slots[0]);
        assert!(
            !bench.reply(Kind::PutResult, 10, |_| {}),
            "a RESULT ahead of a fragment that no call took"
        );
        assert_eq!(bench.outcome(), None);
        assert_eq!(stage(&mut bench, &mut slots), 1, "the fragment goes again");
        assert!(bench.reply(Kind::PutResult, 10, |_| {}));
        assert_eq!(bench.outcome(), Some(UploadOutcome::Published));
    });
}

/// A cancelled upload stages one PUT CANCEL each time it is due: at its cancel, and at each retry while the owner stays silent, also where the upload was cancelled between a BEGIN that led its PREPARE and the owner's answer, and where the poll has room for one frame.
///
/// The case rejects a staging that follows a leading frame by a second frame whatever the upload's frame is: the retry of the cancelled upload then stages two PUT CANCELs, and with room for one frame it stages one and leaves the upload due, so the next poll stages another.
#[test]
fn a_cancelled_upload_stages_one_put_cancel_each_time_it_is_due() {
    for budget in [8, 1] {
        bench(1, |mut bench| {
            assert_eq!(bench.lengths(), Ok(()));
            stood(&mut bench, 8, &[Kind::PutBegin, Kind::PutPrepare]);
            bench.core.cancel(bench.requests, bench.id);
            assert_eq!(staged(&mut bench, 10, budget), [Kind::PutCancel]);
            told(&mut bench, true, true);
            assert_eq!(staged(&mut bench, 10 + RETRY_US - 1, budget), []);
            assert_eq!(
                staged(&mut bench, 10 + RETRY_US, budget),
                [Kind::PutCancel],
                "room for {budget}: the retry of the PUT CANCEL"
            );
            told(&mut bench, true, true);
            assert_eq!(
                staged(&mut bench, 10 + RETRY_US + 1, budget),
                [],
                "room for {budget}: and no second one in the poll behind it"
            );
        });
    }
}
