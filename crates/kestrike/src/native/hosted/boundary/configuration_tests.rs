//! The build of the handle's configuration from a C record: each member reaches its own field, and the record of a valid configuration, with the storage its pointers name, for the cases that start through the boundary.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::super::config_tests::config;
use super::super::{Config, Controller, Dataplane, KeyFunction, PrincipalKey, Slot, Supervision};
use super::abi::{self, Client, Peer, Pool};
use super::configuration::build;
use crate::native::dma::DmaPolicy;
use crate::net::{Caps, ClientConfig, FetchConfig, UploadConfig};
use crate::storage::{HugepageSize, NodeMask, PoolKind, PoolSpec};

/// A C configuration record with the storage its pointers name, which stands while this value does.
pub(super) struct Stated {
    pub(super) record: abi::Config,
    pub(super) pools: Vec<Pool>,
    pub(super) nodes: Vec<u32>,
    clients: Vec<Client>,
    pub(super) slots: Vec<abi::Slot>,
    _endpoints: Vec<Vec<u32>>,
    _peers: Vec<Peer>,
    _paths: [Vec<u8>; 2],
    _key: Vec<u8>,
    _controller: Vec<u8>,
}

/// The record a C caller writes for `config`: the header's two head words, and each leaf value in its member. A controller's two descriptors are the numbers of the configuration's own files, which stand open while `config` does.
pub(super) fn stated(config: &Config) -> Stated {
    let Dataplane {
        pools,
        page,
        nodes,
        reserve,
        descriptors,
        batch,
        port,
        hugepage_dir,
        dma,
        recovery,
        teardown,
        peers,
        engine_bytes,
    } = &config.dataplane;
    let pool = |pool: &PoolSpec| Pool {
        kind: abi::pool_kind(pool.kind),
        count: pool.count,
        buffer_len: pool.buffer_len,
    };
    let client = |client: &ClientConfig| Client {
        fetch_retry_us: client.fetch.retry_us,
        upload_retry_us: client.upload.retry_us,
        bootstrap_retry_us: client.bootstrap_retry_us,
        endpoint: client.endpoint,
        principal: client.principal,
        slots: client.caps.slots,
        window: client.caps.window,
        fetch_attempts: client.fetch.attempts,
        fetch_window: client.fetch.window,
        fetch_boxes: client.fetch.boxes,
        upload_attempts: client.upload.attempts,
        bootstrap_attempts: client.bootstrap_attempts,
        batch: client.batch,
    };
    let pools: Vec<Pool> = pools.iter().map(pool).collect();
    let nodes: Vec<u32> = nodes.nodes().map(|node| node as u32).collect();
    let clients: Vec<Client> = config.clients.iter().map(client).collect();
    let endpoints: Vec<Vec<u32>> = (config.slots.iter())
        .map(|slot| slot.endpoints.clone())
        .collect();
    let slots: Vec<abi::Slot> = (config.slots.iter().zip(&endpoints))
        .map(|(slot, endpoints)| abi::Slot {
            endpoints: endpoints.as_ptr(),
            endpoints_count: endpoints.len() as u32,
            shard: slot.shard,
        })
        .collect();
    let peer = |&(address, port): &(Ipv4Addr, u16)| Peer {
        address: address.octets(),
        port,
    };
    let peers: Vec<Peer> = peers.iter().map(peer).collect();
    let paths = [hugepage_dir, &config.mappings].map(|path| path.as_os_str().as_bytes().to_vec());
    let key = config.key.bytes().to_vec();
    let (controller, requests, acknowledgements) = match &config.supervisor {
        Supervision::Parking => (Vec::new(), 0, 0),
        Supervision::Controller(Controller {
            endpoint,
            requests,
            acknowledgements,
        }) => (
            endpoint.as_bytes().to_vec(),
            requests.as_raw_fd(),
            acknowledgements.as_raw_fd(),
        ),
    };
    let record = abi::Config {
        size: size_of::<abi::Config>() as u32,
        version: abi::VERSION,
        pools: pools.as_ptr(),
        nodes: nodes.as_ptr(),
        peers: peers.as_ptr(),
        hugepage_dir: paths[0].as_ptr(),
        mappings: paths[1].as_ptr(),
        key: key.as_ptr(),
        clients: clients.as_ptr(),
        slots: slots.as_ptr(),
        controller_endpoint: controller.as_ptr(),
        batch: *batch as u64,
        recovery_us: recovery.as_micros() as u64,
        teardown_us: teardown.as_micros() as u64,
        engine_bytes: *engine_bytes as u64,
        idle_sleep_us: config.idle_sleep_us,
        backoff_ceiling_us: config.backoff_ceiling_us,
        silence_floor_us: config.silence_floor_us,
        pools_count: pools.len() as u32,
        nodes_count: nodes.len() as u32,
        peers_count: peers.len() as u32,
        hugepage_dir_len: paths[0].len() as u32,
        mappings_len: paths[1].len() as u32,
        clients_count: clients.len() as u32,
        slots_count: slots.len() as u32,
        page: abi::page(*page),
        reserve: *reserve,
        descriptors: *descriptors,
        no_iommu: abi::no_iommu(dma.allow_no_iommu),
        principal: config.principal,
        key_epoch: config.key_epoch,
        entries: config.entries,
        metadata_cap: config.metadata_cap,
        body_cap: config.body_cap,
        key_function: abi::key_function(config.key_function),
        supervisor: abi::supervisor(&config.supervisor),
        controller_endpoint_len: controller.len() as u32,
        controller_requests: requests,
        controller_acknowledgements: acknowledgements,
        port: *port,
    };
    Stated {
        record,
        pools,
        nodes,
        clients,
        slots,
        _endpoints: endpoints,
        _peers: peers,
        _paths: paths,
        _key: key,
        _controller: controller,
    }
}

/// A number above every 32-bit one, and one above every 16-bit one: a member that lost its high half on the way reads another value.
const WIDE: u64 = 1 << 32;
const BROAD: u32 = 1 << 16;

/// The C client of the place `at` in a list, and the handle's client that record states: each member holds a number no other member of any place holds, the 64-bit ones above the 32-bit numbers and the 32-bit ones above the 16-bit numbers.
fn client_at(at: u32) -> (Client, ClientConfig) {
    let (wide, broad) = (WIDE + u64::from(at) * 100, BROAD + at * 100);
    let stated = Client {
        fetch_retry_us: wide + 31,
        upload_retry_us: wide + 32,
        bootstrap_retry_us: wide + 33,
        endpoint: broad + 34,
        principal: broad + 35,
        slots: broad + 36,
        window: broad + 37,
        fetch_attempts: broad + 38,
        fetch_window: broad + 39,
        fetch_boxes: broad + 40,
        upload_attempts: broad + 41,
        bootstrap_attempts: broad + 42,
        batch: broad + 43,
    };
    let built = ClientConfig {
        endpoint: broad + 34,
        principal: broad + 35,
        caps: Caps {
            slots: broad + 36,
            window: broad + 37,
        },
        fetch: FetchConfig {
            retry_us: wide + 31,
            attempts: broad + 38,
            window: broad + 39,
            boxes: broad + 40,
        },
        upload: UploadConfig {
            retry_us: wide + 32,
            attempts: broad + 41,
        },
        bootstrap_retry_us: wide + 33,
        bootstrap_attempts: broad + 42,
        batch: broad + 43,
    };
    (stated, built)
}

/// Every scalar member of a record holds a number no other scalar member holds, each above the numbers a narrower integer holds, the two enumerators are different members of their sets and the five lists have five lengths, each slot with a shard and a count of endpoints of its own, and the built configuration holds each in the field of that member's name: a build that crossed two scalar members of one width, two retry times or the two deadlines among them, the two enumerators, or two lists' counts, that narrowed a member, or that kept a part of a list, gives another value. The record names the parking supervisor; the controller's channel has a case of its own.
#[test]
fn each_member_of_a_record_reaches_the_field_of_its_name() {
    let pools = [
        Pool {
            kind: abi::pool_kind(PoolKind::PacketReceive),
            count: BROAD + 11,
            buffer_len: BROAD + 12,
        },
        Pool {
            kind: abi::pool_kind(PoolKind::ReadResponse),
            count: BROAD + 13,
            buffer_len: BROAD + 14,
        },
    ];
    let nodes = [3_u32, 70, 500];
    let peers = [2_021_u16, 2_022, 2_023, 2_024].map(|port| Peer {
        address: [10, 20, 30, (port - 2_000) as u8],
        port,
    });
    let places = [0_u32, 1, 2, 3, 4];
    let clients = places.map(|at| client_at(at).0);
    let key: [u8; 32] = std::array::from_fn(|at| at as u8 + 100);
    let endpoints: [u32; 6] = std::array::from_fn(|at| BROAD + 71 + at as u32);
    let slots: [abi::Slot; 6] = std::array::from_fn(|at| abi::Slot {
        endpoints: endpoints[at..].as_ptr(),
        endpoints_count: (endpoints.len() - at) as u32,
        shard: BROAD + 81 + at as u32,
    });
    let record = abi::Config {
        size: size_of::<abi::Config>() as u32,
        version: abi::VERSION,
        pools: pools.as_ptr(),
        nodes: nodes.as_ptr(),
        peers: peers.as_ptr(),
        hugepage_dir: b"/huge".as_ptr(),
        mappings: b"/state/mappings".as_ptr(),
        key: key.as_ptr(),
        clients: clients.as_ptr(),
        slots: slots.as_ptr(),
        controller_endpoint: std::ptr::null(),
        batch: WIDE + 51,
        recovery_us: WIDE + 52,
        teardown_us: WIDE + 53,
        engine_bytes: WIDE + 54,
        idle_sleep_us: WIDE + 55,
        backoff_ceiling_us: WIDE + 56,
        silence_floor_us: WIDE + 57,
        pools_count: 2,
        nodes_count: 3,
        peers_count: 4,
        hugepage_dir_len: 5,
        mappings_len: 15,
        clients_count: 5,
        slots_count: 6,
        page: abi::page(HugepageSize::OneGiB),
        reserve: BROAD + 61,
        descriptors: BROAD + 62,
        no_iommu: abi::no_iommu(false),
        principal: BROAD + 63,
        key_epoch: BROAD + 64,
        entries: BROAD + 65,
        metadata_cap: BROAD + 66,
        body_cap: BROAD + 67,
        key_function: abi::key_function(KeyFunction::KeyNumber),
        supervisor: abi::supervisor(&Supervision::Parking),
        controller_endpoint_len: 0,
        controller_requests: 0,
        controller_acknowledgements: 0,
        port: 6_868,
    };
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let stated = Config {
        dataplane: Dataplane {
            pools: vec![
                pool(PoolKind::PacketReceive, BROAD + 11, BROAD + 12),
                pool(PoolKind::ReadResponse, BROAD + 13, BROAD + 14),
            ],
            page: HugepageSize::OneGiB,
            nodes: NodeMask::from_nodes(&[3, 70, 500]).expect("three nodes the mask holds"),
            reserve: BROAD + 61,
            descriptors: BROAD + 62,
            batch: (1 << 32) + 51,
            port: 6_868,
            hugepage_dir: PathBuf::from("/huge"),
            dma: DmaPolicy {
                allow_no_iommu: false,
            },
            recovery: Duration::from_micros(WIDE + 52),
            teardown: Duration::from_micros(WIDE + 53),
            peers: [(21, 2_021_u16), (22, 2_022), (23, 2_023), (24, 2_024)]
                .map(|(last, port)| (Ipv4Addr::new(10, 20, 30, last), port))
                .to_vec(),
            engine_bytes: (1 << 32) + 54,
        },
        mappings: PathBuf::from("/state/mappings"),
        principal: BROAD + 63,
        key: PrincipalKey::from_bytes(key),
        key_epoch: BROAD + 64,
        clients: places.map(|at| client_at(at).1).to_vec(),
        slots: (0..6)
            .map(|at| Slot {
                shard: BROAD + 81 + at as u32,
                endpoints: endpoints[at..].to_vec(),
            })
            .collect(),
        key_function: KeyFunction::KeyNumber,
        entries: BROAD + 65,
        metadata_cap: BROAD + 66,
        body_cap: BROAD + 67,
        idle_sleep_us: WIDE + 55,
        backoff_ceiling_us: WIDE + 56,
        silence_floor_us: WIDE + 57,
        supervisor: Supervision::Parking,
    };
    // SAFETY: each pointer of the record names an array or a string of this frame, of the count or the length beside it.
    let built = unsafe { build(&record) }.expect("the record states a configuration");
    // A configuration compares by its printed form, which holds every field but the credential.
    assert_eq!(format!("{built:?}"), format!("{stated:?}"));
    assert_eq!(built.key.bytes(), &key);
}

/// The controller supervisor's channel reaches the built configuration from a record that names it: the endpoint's id, and under descriptors of the build's own the device of each of the two members, the requests' and the acknowledgements'. The controller's number reads back as the controller, is another than the parking one's, and the word behind it numbers no supervisor. A channel whose descriptor is not open builds nothing, for each of the two in its turn. The caller's two descriptors stay open behind each refusal, behind the build and behind the drop of the configuration it built, which closes the build's own duplicates alone.
///
/// The case rejects a build that crosses the two descriptors, one that takes the caller's descriptors as its own, which the drop then closes, and one that forms a channel over a descriptor it could not duplicate.
#[cfg_attr(miri, ignore = "opens two devices, which Miri's isolation refuses")]
#[test]
fn a_controller_s_channel_is_built_over_duplicates_of_its_two_descriptors_which_stay_the_caller_s()
{
    let device = |path: &str| Arc::new(File::open(path).expect("the device opens"));
    let channel = Controller {
        endpoint: "endpoint-7".to_owned(),
        requests: device("/dev/null"),
        acknowledgements: device("/dev/zero"),
    };
    let controlled = Supervision::Controller(channel.clone());
    let (parking, number) = (
        abi::supervisor(&Supervision::Parking),
        abi::supervisor(&controlled),
    );
    assert_eq!(abi::supervisor_of(number), Some(true));
    assert!(number != parking && number != 0);
    assert_eq!(abi::supervisor_of(parking.max(number) + 1), None);
    let valid = stated(&Config {
        supervisor: controlled,
        ..config()
    });
    let closed: [fn(&mut abi::Config); 2] = [
        |record| record.controller_requests = -1,
        |record| record.controller_acknowledgements = -1,
    ];
    for close in closed {
        let mut record = valid.record;
        close(&mut record);
        // SAFETY: each pointer of the record names storage `valid` holds.
        assert!(unsafe { build(&record) }.is_none());
    }
    // SAFETY: as above.
    let built = unsafe { build(&valid.record) }.expect("both descriptors are open");
    let Supervision::Controller(own) = &built.supervisor else {
        panic!("the record names the controller supervisor");
    };
    assert_eq!(own.endpoint, channel.endpoint);
    let same = |built: &File, stated: &File| {
        let device = |file: &File| file.metadata().expect("the device's metadata").rdev();
        device(built) == device(stated) && built.as_raw_fd() != stated.as_raw_fd()
    };
    assert!(same(&own.requests, &channel.requests), "the requests' end");
    assert!(
        same(&own.acknowledgements, &channel.acknowledgements),
        "the acknowledgements' end"
    );
    drop(built);
    for end in [&channel.requests, &channel.acknowledgements] {
        assert!(end.metadata().is_ok(), "the caller's descriptor is open");
    }
}

/// The case below by its whole name, which its child runs alone.
const CLOSED_NUMBER: &str = "native::hosted::boundary::configuration_tests::a_closed_acknowledgements_number_that_the_requests_duplicate_takes_builds_no_channel";

/// A record whose acknowledgements' number names no open descriptor builds nothing also where that number is the one the build's duplicate of the requests' descriptor takes: the lowest number from 3 up that names no open descriptor. The number still names none behind the refusal. A record whose two members name one open descriptor builds a channel with both ends on that descriptor's device, under two numbers of the build's own.
///
/// The case runs in a process of its own, where no other case opens or closes a descriptor beside it, so the number a duplicate takes is the one the case reads free.
///
/// The case rejects a build that takes its own duplicate of the requests' descriptor, which stands under the closed number, for the acknowledgements' descriptor, and a build that refuses two members of one number.
#[cfg_attr(miri, ignore = "opens two devices, which Miri's isolation refuses")]
#[test]
fn a_closed_acknowledgements_number_that_the_requests_duplicate_takes_builds_no_channel() {
    crate::exact_child::run(CLOSED_NUMBER, Duration::from_secs(60), || {
        let device = |path: &str| Arc::new(File::open(path).expect("the device opens"));
        let channel = Controller {
            endpoint: "endpoint-7".to_owned(),
            requests: device("/dev/null"),
            acknowledgements: device("/dev/zero"),
        };
        let valid = stated(&Config {
            supervisor: Supervision::Controller(channel.clone()),
            ..config()
        });
        // SAFETY: the call passes two integers and reads no memory; the kernel refuses a number that names no open descriptor.
        let open = |number: i32| unsafe { libc::fcntl(number, libc::F_GETFD) } != -1;
        let free = (3..).find(|number| !open(*number)).expect("a free number");
        let mut record = valid.record;
        record.controller_acknowledgements = free;
        // SAFETY: each pointer of the record names storage `valid` holds.
        let built = unsafe { build(&record) };
        assert!(built.is_none(), "a channel over the closed number {free}");
        assert!(!open(free), "the refused build left a descriptor open");
        let mut record = valid.record;
        record.controller_acknowledgements = record.controller_requests;
        // SAFETY: as above.
        let built = unsafe { build(&record) }.expect("both members name an open descriptor");
        let Supervision::Controller(own) = &built.supervisor else {
            panic!("the record names the controller supervisor");
        };
        let device = |file: &File| file.metadata().expect("the device's metadata").rdev();
        let numbers = [&own.requests, &own.acknowledgements].map(|end| end.as_raw_fd());
        assert_eq!(device(&own.requests), device(&channel.requests));
        assert_eq!(device(&own.acknowledgements), device(&channel.requests));
        assert!(numbers[0] != numbers[1] && !numbers.contains(&record.controller_requests));
    });
}

/// The case below by its whole name, which its child runs alone.
const SHARED: &str = "native::hosted::boundary::configuration_tests::each_end_of_a_controller_s_channel_shares_its_caller_s_open_file_and_a_refused_record_leaves_no_descriptor";

/// Each end of the built channel is a duplicate of its caller's descriptor and no second open of the caller's file, and a record that is refused behind the first duplicate leaves no descriptor open. The caller's two descriptors name two files of the case's own in memory, of 8 and of 16 bytes, and stand at the offsets 3 and 5. Each end of the build names its caller's file by its inode and its length, under a number of its own, and reads its caller's offset; a seek through the build's end moves the caller's descriptor by the same byte, so the two numbers name one open file. The process holds two open descriptors more behind the build and none more behind the drop of what was built, by the whole listing of its own descriptors under `/proc`, whatever their numbers. A record whose acknowledgements' number names no open descriptor, and is another number than the one the requests' duplicate takes, builds nothing, and the count of open descriptors stands where it stood ahead of it: the duplicate of the requests' end was closed.
///
/// The case runs in a process of its own, where no other case opens or closes a descriptor beside it, so the count is the build's.
///
/// The case rejects a build that opens each end's file anew, whose descriptor starts at offset 0 and moves alone; one that crosses the two ends; one that keeps a third descriptor, under a number of 1024 or more as under a lower one; and one that leaves the requests' duplicate open behind an acknowledgements' end it could not duplicate.
#[cfg_attr(
    miri,
    ignore = "makes two files in memory and runs in a child, which Miri's isolation refuses"
)]
#[test]
fn each_end_of_a_controller_s_channel_shares_its_caller_s_open_file_and_a_refused_record_leaves_no_descriptor()
 {
    crate::exact_child::run(SHARED, Duration::from_secs(60), || {
        // A file in memory of `len` bytes whose one descriptor stands at `offset`.
        let file = |name: &std::ffi::CStr, len: usize, offset: u64| {
            // SAFETY: `name` is a C string, and a result that is not negative is a descriptor this call opened, which no other value owns.
            let made = unsafe { libc::memfd_create(name.as_ptr(), 0) };
            assert!(made >= 0, "a file in memory");
            // SAFETY: as above.
            let mut file = unsafe { File::from_raw_fd(made) };
            file.write_all(&vec![b'x'; len]).expect("the file's bytes");
            let stands = file.seek(SeekFrom::Start(offset)).expect("the offset");
            assert_eq!(stands, offset);
            Arc::new(file)
        };
        let channel = Controller {
            endpoint: "endpoint-7".to_owned(),
            requests: file(c"requests", 8, 3),
            acknowledgements: file(c"acknowledgements", 16, 5),
        };
        let valid = stated(&Config {
            supervisor: Supervision::Controller(channel.clone()),
            ..config()
        });
        // SAFETY: the call passes two integers and reads no memory; the kernel refuses a number that names no open descriptor.
        let open = |number: i32| unsafe { libc::fcntl(number, libc::F_GETFD) } != -1;
        // The whole listing of the process's own descriptors, with no bound on a number. The listing reads through a descriptor of its own, which each count holds alike.
        let listed =
            || std::fs::read_dir("/proc/self/fd").expect("the process lists its descriptors");
        let count = || listed().count();
        // SAFETY: the call passes three integers and reads no memory: it moves the descriptor's offset by `by` bytes and returns where it stands.
        let moved =
            |file: &File, by: i64| unsafe { libc::lseek(file.as_raw_fd(), by, libc::SEEK_CUR) };
        let named = |file: &File| {
            let metadata = file.metadata().expect("the file's metadata");
            (metadata.dev(), metadata.ino(), metadata.len())
        };
        let stood = count();
        // SAFETY: each pointer of the record names storage `valid` holds.
        let built = unsafe { build(&valid.record) }.expect("both descriptors are open");
        let Supervision::Controller(own) = &built.supervisor else {
            panic!("the record names the controller supervisor");
        };
        assert_eq!(count(), stood + 2, "the build holds two descriptors");
        let ends = [
            ("requests", &own.requests, &channel.requests, 8, 3),
            (
                "acknowledgements",
                &own.acknowledgements,
                &channel.acknowledgements,
                16,
                5,
            ),
        ];
        for (name, own, caller, len, offset) in ends {
            assert_ne!(
                own.as_raw_fd(),
                caller.as_raw_fd(),
                "{name}: a number of its own"
            );
            assert_eq!(named(own), named(caller), "{name}: the caller's file");
            assert_eq!(named(own).2, len, "{name}: and not the other end's");
            assert_eq!(moved(own, 0), offset, "{name}: the caller's offset");
            assert_eq!(
                moved(own, 1),
                offset + 1,
                "{name}: a seek through the build's end"
            );
            assert_eq!(
                moved(caller, 0),
                offset + 1,
                "{name}: moves the caller's descriptor"
            );
        }
        drop(built);
        assert_eq!(count(), stood, "the drop closes the build's two alone");
        // A closed number that the requests' duplicate does not take: that duplicate takes the first free number from 3 up, and this is the next free one behind it.
        let free = (3..).find(|number| !open(*number)).expect("a free number");
        let closed = (free + 1..).find(|number| !open(*number));
        let mut record = valid.record;
        record.controller_acknowledgements = closed.expect("a second free number");
        // SAFETY: as above.
        let refused = unsafe { build(&record) };
        assert!(
            refused.is_none(),
            "a channel over a closed acknowledgements' end"
        );
        assert_eq!(
            count(),
            stood,
            "the refused build left its duplicate of the requests' end open"
        );
    });
}

/// A null pointer beside a count or a length of zero is the empty list or path, for each of the five lists, a slot's endpoints and the two paths: the build forms the configuration, with that member empty, and reads through no null pointer.
#[test]
fn a_null_pointer_beside_no_count_is_the_empty_list_or_path() {
    let valid = stated(&config());
    let mut record = valid.record;
    (record.pools, record.pools_count) = (std::ptr::null(), 0);
    (record.nodes, record.nodes_count) = (std::ptr::null(), 0);
    (record.peers, record.peers_count) = (std::ptr::null(), 0);
    (record.clients, record.clients_count) = (std::ptr::null(), 0);
    (record.slots, record.slots_count) = (std::ptr::null(), 0);
    (record.hugepage_dir, record.hugepage_dir_len) = (std::ptr::null(), 0);
    (record.mappings, record.mappings_len) = (std::ptr::null(), 0);
    // SAFETY: each list and each path of the record is null beside no count, and the credential names storage `valid` holds.
    let built = unsafe { build(&record) }.expect("empty lists and paths state a configuration");
    let dataplane = &built.dataplane;
    assert!(dataplane.pools.is_empty() && dataplane.nodes.is_empty());
    assert!(dataplane.peers.is_empty() && built.clients.is_empty());
    assert!(built.slots.is_empty());
    assert!(dataplane.hugepage_dir.as_os_str().is_empty() && built.mappings.as_os_str().is_empty());
    let mut record = valid.record;
    let no_endpoints = [abi::Slot {
        endpoints: std::ptr::null(),
        endpoints_count: 0,
        shard: 9,
    }];
    (record.slots, record.slots_count) = (no_endpoints.as_ptr(), 1);
    // SAFETY: the one slot stands in this frame and its endpoints are null beside no count; every other pointer names storage `valid` holds.
    let built = unsafe { build(&record) }.expect("a slot of no endpoint states a configuration");
    assert_eq!((built.slots.len(), built.slots[0].shard), (1, 9));
    assert!(built.slots[0].endpoints.is_empty());
}

/// The node the cap case stands in the last place a list at its cap holds: one the mask holds and no other place of the list names.
const LAST_NODE: u32 = 1_000;

/// Each list is read up to the lists' cap and each path up to the paths', whole, and one element or one byte more is refused: a list of the cap's count over storage of one more builds a configuration that holds the cap's count of it, the last place among them, and the count above it builds nothing. The slots' endpoints together are held to the lists' cap too: two lists that each fit and together pass it build nothing. A member read under the other kind's cap, under none, or short of its count, fails one of the three, and a build that sums no endpoints fails the last.
#[test]
fn each_list_and_each_path_is_read_up_to_its_own_cap_and_refused_above_it() {
    let valid = stated(&config());
    let over = abi::LIST_CAP as usize + 1;
    let pools = vec![valid.pools[0]; over];
    let mut nodes = vec![valid.nodes[0]; over];
    nodes[abi::LIST_CAP as usize - 1] = LAST_NODE;
    let peers = vec![
        Peer {
            address: [10, 0, 0, 1],
            port: 9,
        };
        over
    ];
    let clients = vec![valid.clients[0]; over];
    let endpoints = vec![0_u32; over];
    // Each slot names one endpoint of this case's own array, so the slots' row stands at the cap of their endpoints together as well.
    let one = abi::Slot {
        endpoints: endpoints.as_ptr(),
        endpoints_count: 1,
        shard: 1,
    };
    let slots = vec![one; over];
    let path = vec![b'/'; abi::PATH_CAP as usize + 1];
    type Stand = Box<dyn Fn(&mut abi::Config, u32)>;
    type Held = fn(&Config) -> usize;
    let (pools, nodes, peers) = (pools.as_ptr(), nodes.as_ptr(), peers.as_ptr());
    let (clients, slots, path) = (clients.as_ptr(), slots.as_ptr(), path.as_ptr());
    let last_node: Held = |built| match built.dataplane.nodes.contains(LAST_NODE as usize) {
        true => abi::LIST_CAP as usize,
        false => 0,
    };
    let members: [(&str, u32, Stand, Held); 7] = [
        (
            "pools",
            abi::LIST_CAP,
            Box::new(move |record, count| (record.pools, record.pools_count) = (pools, count)),
            |built| built.dataplane.pools.len(),
        ),
        (
            "nodes",
            abi::LIST_CAP,
            Box::new(move |record, count| (record.nodes, record.nodes_count) = (nodes, count)),
            last_node,
        ),
        (
            "peers",
            abi::LIST_CAP,
            Box::new(move |record, count| (record.peers, record.peers_count) = (peers, count)),
            |built| built.dataplane.peers.len(),
        ),
        (
            "clients",
            abi::LIST_CAP,
            Box::new(move |record, count| {
                (record.clients, record.clients_count) = (clients, count);
            }),
            |built| built.clients.len(),
        ),
        (
            "slots",
            abi::LIST_CAP,
            Box::new(move |record, count| (record.slots, record.slots_count) = (slots, count)),
            |built| built.slots.len(),
        ),
        (
            "hugepage_dir",
            abi::PATH_CAP,
            Box::new(move |record, len| {
                (record.hugepage_dir, record.hugepage_dir_len) = (path, len);
            }),
            |built| built.dataplane.hugepage_dir.as_os_str().len(),
        ),
        (
            "mappings",
            abi::PATH_CAP,
            Box::new(move |record, len| (record.mappings, record.mappings_len) = (path, len)),
            |built| built.mappings.as_os_str().len(),
        ),
    ];
    for (member, cap, stand, held) in members {
        let mut record = valid.record;
        stand(&mut record, cap);
        // SAFETY: the member stands over storage of one element more than its cap, and every other pointer names storage `valid` holds.
        let built = unsafe { build(&record) }.unwrap_or_else(|| panic!("{member} at its cap"));
        assert_eq!(held(&built), cap as usize, "{member} whole at its cap");
        stand(&mut record, cap + 1);
        // SAFETY: as above; the storage holds the element the count above the cap names.
        assert!(
            unsafe { build(&record) }.is_none(),
            "{member} above its cap"
        );
    }
    for (count, held) in [
        (abi::LIST_CAP, Some(abi::LIST_CAP as usize)),
        (abi::LIST_CAP + 1, None),
    ] {
        let wide = [abi::Slot {
            endpoints: endpoints.as_ptr(),
            endpoints_count: count,
            shard: 1,
        }];
        let mut record = valid.record;
        (record.slots, record.slots_count) = (wide.as_ptr(), 1);
        // SAFETY: the one slot stands in this frame over endpoints of one element more than the cap, and every other pointer names storage `valid` holds.
        let built = unsafe { build(&record) };
        let read = built.map(|built| built.slots[0].endpoints.len());
        assert_eq!(read, held, "a slot of {count} endpoints");
    }
    // The slots' endpoints together stand under the lists' cap as well: two slots over the one array, whose counts sum to the cap, build a configuration that holds every endpoint of both, and one endpoint more builds nothing, though each list fits.
    for (first, held) in [
        (abi::LIST_CAP - 1, Some(abi::LIST_CAP as usize)),
        (abi::LIST_CAP, None),
    ] {
        let pair = [first, 1].map(|endpoints_count| abi::Slot {
            endpoints: endpoints.as_ptr(),
            endpoints_count,
            shard: 1,
        });
        let mut record = valid.record;
        (record.slots, record.slots_count) = (pair.as_ptr(), 2);
        // With no path the build's only allocations are its copies of the lists, so a count that stands still shows that the refusal came ahead of every copy.
        (record.hugepage_dir_len, record.mappings_len) = (0, 0);
        let before = crate::instrument::allocations();
        // SAFETY: both slots stand in this frame over endpoints of one element more than the cap, and every other pointer names storage `valid` holds.
        let built = unsafe { build(&record) };
        let copied = crate::instrument::allocations() != before;
        let endpoints = |built: Config| built.slots.iter().map(|slot| slot.endpoints.len()).sum();
        let read: Option<usize> = built.map(endpoints);
        let formed = (held, held.is_some());
        assert_eq!(
            (read, copied),
            formed,
            "slots of {first} endpoints and of one"
        );
    }
}
