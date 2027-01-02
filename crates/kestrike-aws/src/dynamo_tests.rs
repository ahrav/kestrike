use std::cell::RefCell;
use std::collections::BTreeSet;
use std::num::{NonZeroU16, NonZeroU32};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kestrike::failover::evidence::Pair;
use kestrike::failover::identity::Exhid;
use kestrike::failover::records::{
    CodecError, CoveragePage, CreationSource, ERA, EventKind, Host, Layout, Lineage, Namespace,
    Reach, Record, RecordedPair, ShardRecord, VolumeId, VolumeRecord, VolumeState, attachment_key,
};
use kestrike::failover::standbys::Zone;
use kestrike::net::EntropyError;
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::store::dynamo::{Dynamo, Exchange, Fault, classify};
use kestrike::storage::store::{
    Client as StoreClient, ITEM_LIMIT, Item, Key, Outcome, RecordClass, Refusal, Regression, Store,
    StoreError, Tallied, Unavailable, Version, Watermark, WatermarkLog, Write,
};
use serde_json::{Value, json};

use super::{CallFaults, Faults, OpenError, Table};
use crate::DYNAMODB;
use crate::client::Stage;
use crate::config::Config;
use crate::credentials::Role;
use crate::fake_table::{FakeTable, ITEM_BYTES, Plant, TABLE_ID};
use crate::loopback::{
    Answer, CAP, Counting, Credentials, Expect, Manual, Resend, Scripted, Server, faults, greet,
    metadata, origin, refused, reply, serve, service, settled, silent, warmed,
};
use crate::wire::{Https, Lost, LostAt, Reply, Request, Wire};

const NAME: &str = "kestrike-store";
const NONCE: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
const DEADLINE: Duration = Duration::from_secs(1);
const CONDITION_FAILED: &str = "com.amazonaws.dynamodb.v20120810#ConditionalCheckFailedException";

fn metadata_address() -> std::net::SocketAddr {
    static METADATA: OnceLock<Server> = OnceLock::new();
    METADATA
        .get_or_init(|| {
            metadata(Arc::new(Mutex::new(Credentials::Serve {
                key: "AKIDTABLE",
                expiry: origin() + Duration::from_secs(3600),
            })))
        })
        .address
}

fn store_client<W: Wire>(wire: W, host: &str, deadline: Duration) -> crate::Client<W, Manual> {
    let clock = Manual::at(origin());
    let role = warmed(metadata_address(), &clock);
    let config = Config::new(service(deadline), "us-east-1")
        .unwrap()
        .at(host.to_owned());
    crate::Client::new(config, wire, role, clock)
}

fn table_at<W: Wire>(wire: W, host: &str, deadline: Duration) -> Table<W, Manual> {
    Table {
        client: store_client(wire, host, deadline),
        name: NAME.to_owned(),
        namespace: Namespace::new([0x5a; 16]).unwrap(),
        nonce: NONCE,
        writes: 0,
        faults: Faults::default(),
        opened: Instant::now(),
        asked: None,
        calls: super::Calls::NONE,
    }
}

fn opened(fake: &FakeTable) -> Table<FakeTable, Manual> {
    Table::open(store_client(fake.clone(), "fake", DEADLINE), NAME).unwrap()
}

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Watermark>>);

impl WatermarkLog for Log {
    fn load(&self) -> std::io::Result<Watermark> {
        Ok(self.0.borrow().clone())
    }

    fn record(&mut self, mark: &Watermark) -> std::io::Result<()> {
        *self.0.borrow_mut() = mark.clone();
        Ok(())
    }
}

type Over = StoreClient<Dynamo<Table<FakeTable, Manual>>, Log>;

fn over(fake: &FakeTable) -> Over {
    logged(fake, &Log::default())
}

fn logged(fake: &FakeTable, log: &Log) -> Over {
    StoreClient::open(Dynamo(opened(fake)), log.clone()).unwrap()
}

fn shard() -> Shard {
    Shard::new(7).unwrap()
}

fn record() -> ShardRecord {
    ShardRecord {
        shard: shard(),
        generation: ShardGeneration::new(3).unwrap(),
        active: VolumeId::new("vol-0a").unwrap(),
        owner: Host::new(11).unwrap(),
        attempts: 0,
        spare: Some((VolumeId::new("vol-0b").unwrap(), Host::new(12).unwrap())),
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::new(2).unwrap(),
        page_cap: NonZeroU32::new(4096).unwrap(),
        namespace: Namespace::new(super::uuid(TABLE_ID).unwrap()).unwrap(),
        ancestry: Default::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

fn seeded() -> FakeTable {
    let fake = FakeTable::new();
    over(&fake).create_shard(record()).unwrap();
    fake
}

fn attempts(fake: &FakeTable) -> u32 {
    let mut reader = over(fake);
    reader
        .read::<ShardRecord>(Key::Shard(shard()))
        .unwrap()
        .value()
        .attempts
}

fn described(fields: &Value) -> String {
    let mut table = json!({
        "TableName": NAME,
        "TableId": TABLE_ID,
        "AttributeDefinitions": [{ "AttributeName": "pk", "AttributeType": "S" }],
        "KeySchema": [{ "AttributeName": "pk", "KeyType": "HASH" }],
    });
    for (name, value) in fields.as_object().unwrap() {
        table[name] = value.clone();
    }
    json!({ "Table": table }).to_string()
}

fn image(field: &str, value: &Value) -> Value {
    let mut item = json!({
        "pk": { "S": "shard#7" },
        "ver": { "N": "4" },
        "val": { "B": "cmVjb3Jk" },
        "wid": { "B": "AQIDBAUGBwgAAAAAAAAAAQ==" },
    });
    item[field] = value.clone();
    item
}

fn without(field: &str) -> Value {
    let mut item = image(field, &Value::Null);
    item.as_object_mut().unwrap().remove(field);
    item
}

#[test]
fn open_takes_the_table_id_as_the_namespace() {
    let fake = FakeTable::new();
    let table = opened(&fake);
    assert_eq!(
        table.namespace().bytes(),
        [
            0x8c, 0x2b, 0x0d, 0x9e, 0x6f, 0x1a, 0x4c, 0x3e, 0x9b, 0x7d, 0x2a, 0x5e, 0x4f, 0x6c,
            0x1d, 0x03
        ]
    );
    assert_eq!(
        fake.requests(),
        [("DescribeTable".to_owned(), json!({ "TableName": NAME }))]
    );
}

#[test]
fn a_table_prints_its_name_and_namespace_and_no_other_field() {
    let table = opened(&FakeTable::new());
    assert_eq!(
        format!("{table:?}"),
        format!(
            "Table {{ name: {NAME:?}, namespace: {:?}, .. }}",
            table.namespace()
        )
    );
}

#[test]
fn every_request_names_the_opened_table() {
    let fake = FakeTable::with_id("0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0");
    let mut table =
        Table::open(store_client(fake.clone(), "fake", DEADLINE), "other-table").unwrap();
    assert_eq!(
        table.namespace().bytes(),
        [
            0x0f, 0x1e, 0x2d, 0x3c, 0x4b, 0x5a, 0x69, 0x78, 0x87, 0x96, 0xa5, 0xb4, 0xc3, 0xd2,
            0xe1, 0xf0
        ]
    );
    table.write("shard#7", &Write::Create(Vec::new())).unwrap();
    table.get("shard#7").unwrap();
    let actions: Vec<(String, Value)> = fake
        .requests()
        .into_iter()
        .map(|(action, body)| (action, body["TableName"].clone()))
        .collect();
    assert_eq!(
        actions,
        [
            ("DescribeTable".to_owned(), json!("other-table")),
            ("PutItem".to_owned(), json!("other-table")),
            ("GetItem".to_owned(), json!("other-table")),
        ]
    );
}

#[test]
fn open_refuses_an_unusable_table_id_with_one_request() {
    for table_id in [
        "00000000-0000-0000-0000-000000000000",
        "8c2b0d9e6f1a4c3e9b7d2a5e4f6c1d03",
        "8c2b0d9e-6f1a-4c3e-9b7d-2a5e4f6c1dzz",
        "8c2b0d9e-6f1a-4c3e-9b7d-2a5e4f6c1d0",
        "+c2b0d9e-6f1a-4c3e-9b7d-2a5e4f6c1d03",
        "8c2b0d9e-6f1a-4c3e-9b7d-2a5e4f6c1dé",
    ] {
        let fake = FakeTable::with_id(table_id);
        assert_eq!(
            Table::open(store_client(fake.clone(), "fake", DEADLINE), NAME).err(),
            Some(OpenError::Reply),
            "{table_id}"
        );
        assert_eq!(fake.requests().len(), 1, "{table_id}");
    }
}

const NOT_FOUND: &str = "com.amazonaws.dynamodb.v20120810#ResourceNotFoundException";
const INTERNAL: &str = "com.amazon.coral.service#InternalServerError";
const THROTTLED: &str = "com.amazon.coral.availability#ThrottlingException";

fn lost() -> Plant {
    Plant::Lose { apply: true }
}

fn answered(status: u16, body: &str) -> Plant {
    Plant::Reply {
        apply: false,
        status,
        body: body.to_owned(),
    }
}

fn coded(status: u16, code: &str) -> Plant {
    answered(status, &json!({ "__type": code }).to_string())
}

#[test]
fn open_sends_a_second_request_after_a_lost_call_a_5xx_or_a_throttle() {
    let firsts = [
        lost(),
        coded(500, INTERNAL),
        coded(503, "com.amazonaws.dynamodb.v20120810#ServiceUnavailable"),
        coded(500, "Bad\nCode"),
        answered(500, "[]"),
        answered(503, "<html>Service Unavailable</html>"),
        coded(400, THROTTLED),
        coded(
            400,
            "com.amazonaws.dynamodb.v20120810#ProvisionedThroughputExceededException",
        ),
        coded(400, "com.amazonaws.dynamodb.v20120810#RequestLimitExceeded"),
    ];
    for first in firsts {
        let fake = FakeTable::new();
        fake.plant(first.clone());
        let opened = Table::open(store_client(fake.clone(), "fake", DEADLINE), NAME);
        assert_eq!(
            opened.map(|table| table.namespace()),
            Ok(Namespace::new(super::uuid(TABLE_ID).unwrap()).unwrap()),
            "{first:?}"
        );
        let describe = ("DescribeTable".to_owned(), json!({ "TableName": NAME }));
        assert_eq!(fake.requests(), [describe.clone(), describe], "{first:?}");
    }
}

#[test]
fn open_ends_at_its_first_request_for_a_refusal() {
    let valid = described(&json!({}));
    let long = "x".repeat(257);
    let denied = "com.amazon.coral.service#AccessDeniedException";
    let refusals = [
        (coded(400, NOT_FOUND), OpenError::Code(NOT_FOUND.into())),
        (coded(400, denied), OpenError::Code(denied.into())),
        (coded(400, "Bad\nCode"), OpenError::Status(400)),
        (coded(400, &long), OpenError::Status(400)),
        (
            answered(400, r#"{"message":"no code"}"#),
            OpenError::Status(400),
        ),
        (answered(307, &valid), OpenError::Status(307)),
        (answered(201, &valid), OpenError::Status(201)),
    ];
    for (first, refusal) in refusals {
        let fake = FakeTable::new();
        fake.plant(first.clone());
        assert_eq!(
            Table::open(store_client(fake.clone(), "fake", DEADLINE), NAME).err(),
            Some(refusal),
            "{first:?}"
        );
        assert_eq!(fake.requests().len(), 1, "{first:?}");
    }
}

#[test]
fn an_open_whose_two_calls_fail_returns_the_second_call_s_error() {
    let ends = [
        (
            [lost(), coded(500, INTERNAL)],
            r#"DescribeTable returned "com.amazon.coral.service#InternalServerError""#,
        ),
        (
            [coded(400, THROTTLED), answered(503, "<html></html>")],
            "DescribeTable answered HTTP 503 with no code",
        ),
        (
            [answered(503, ""), coded(400, NOT_FOUND)],
            r#"DescribeTable returned "com.amazonaws.dynamodb.v20120810#ResourceNotFoundException""#,
        ),
    ];
    for (plants, line) in ends {
        let fake = FakeTable::new();
        for plant in plants {
            fake.plant(plant);
        }
        fake.plant(lost());
        let ended = Table::open(store_client(fake.clone(), "fake", DEADLINE), NAME);
        assert_eq!(
            ended.err().map(|error| error.to_string()),
            Some(line.to_owned())
        );
        assert_eq!(fake.requests().len(), 2, "{line}");
    }
    let fake = FakeTable::new();
    for plant in [coded(500, INTERNAL), lost(), lost()] {
        fake.plant(plant);
    }
    assert!(matches!(
        Table::open(store_client(fake.clone(), "fake", DEADLINE), NAME),
        Err(OpenError::Call(fault)) if fault.action == "DescribeTable" && fault.stage == Stage::Exchange
    ));
    assert_eq!(fake.requests().len(), 2);
    assert_eq!(
        OpenError::Code("Bad\nCode".into()).to_string(),
        r#"DescribeTable returned "Bad\nCode""#
    );
}

#[test]
fn an_open_that_ends_at_its_lookup_prints_the_step_in_its_line() {
    fn unreachable(_: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        Err(std::io::ErrorKind::HostUnreachable.into())
    }
    let client = store_client(Https::resolving(unreachable), "absent.invalid:80", DEADLINE);
    let line = Table::open(client, NAME).unwrap_err().to_string();
    let head = "DescribeTable call failed: Fault { action: \"DescribeTable\", stage: Connect, \
                step: lookup, kind: HostUnreachable, elapsed: ";
    assert!(line.starts_with(head), "{line}");
}

fn unwarmed(fake: &FakeTable, delay: Duration) -> (crate::Client<FakeTable, Manual>, Server) {
    let metadata = crate::loopback::slow_metadata([delay; 3]);
    let config = Config::new(service(DEADLINE), "us-east-1")
        .unwrap()
        .at("fake".to_owned());
    let role = Role::at(metadata.address);
    let client = crate::Client::new(config, fake.clone(), role, Manual::at(origin()));
    (client, metadata)
}

#[test]
fn an_open_whose_call_ends_at_the_credential_wait_describes_the_table_once_more() {
    let fake = FakeTable::new();
    let (client, metadata) = unwarmed(&fake, Duration::from_millis(200));
    let table = Table::open(client, NAME).unwrap();
    assert_eq!(
        table.namespace().bytes(),
        [
            0x8c, 0x2b, 0x0d, 0x9e, 0x6f, 0x1a, 0x4c, 0x3e, 0x9b, 0x7d, 0x2a, 0x5e, 0x4f, 0x6c,
            0x1d, 0x03
        ]
    );
    assert_eq!(
        fake.requests(),
        [("DescribeTable".to_owned(), json!({ "TableName": NAME }))]
    );
    assert_eq!(metadata.served.requests(), 3);
}

#[test]
fn an_open_whose_second_call_ends_at_the_credential_wait_ends_there() {
    let ms = Duration::from_millis;
    let fake = FakeTable::new();
    let (client, metadata) = unwarmed(&fake, ms(400));
    let start = Instant::now();
    let ended = Table::open(client, NAME);
    let elapsed = start.elapsed();
    let fault = match ended {
        Err(OpenError::Call(fault)) => fault,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        (fault.action, fault.stage, fault.kind),
        (
            "DescribeTable",
            Stage::Credentials,
            std::io::ErrorKind::TimedOut
        )
    );
    assert!(elapsed >= ms(1000), "{elapsed:?}");
    assert!(elapsed < ms(1500), "{elapsed:?}");
    assert!(fake.requests().is_empty());
    assert_eq!(metadata.served.await_requests(3), 3);
}

#[test]
fn an_open_s_second_call_runs_under_a_deadline_of_its_own() {
    let ms = Duration::from_millis;
    let metadata = crate::loopback::slow_metadata([ms(200); 3]);
    let body = described(&json!({}));
    let table = serve(move |_| {
        thread::sleep(ms(600));
        Answer::Reply(reply("200 OK", body.as_bytes()))
    });
    let config = Config::new(service(DEADLINE), "us-east-1")
        .unwrap()
        .at(table.host());
    let role = Role::at(metadata.address);
    let client = crate::Client::new(config, Https::plain(), role, Manual::at(origin()));
    let start = Instant::now();
    let opened = Table::open(client, NAME);
    let elapsed = start.elapsed();
    assert!(
        opened.is_ok(),
        "{:?} after {elapsed:?}",
        opened.as_ref().err()
    );
    // Credential retrieval takes at least 600 ms, and the table delays its reply by another 600 ms.
    assert!(elapsed >= ms(1200), "{elapsed:?}");
    assert_eq!(table.served.requests(), 1);
    assert_eq!(metadata.served.requests(), 3);
}

#[test]
fn open_refuses_an_unusable_reply_or_a_table_keyed_otherwise() {
    let valid = described(&json!({}));
    let tagged =
        json!({ "__type": "x", "Table": serde_json::from_str::<Value>(&valid).unwrap()["Table"] });
    let replies = [
        (200, tagged.to_string()),
        (200, "{}".to_owned()),
        (200, r#"{"Table":{}}"#.to_owned()),
        (200, described(&json!({ "TableId": 7 }))),
        (200, described(&json!({ "TableId": null }))),
        (200, {
            let mut table: Value = serde_json::from_str(&valid).unwrap();
            table["Table"].as_object_mut().unwrap().remove("TableId");
            table.to_string()
        }),
        (200, {
            let mut reply: Value = serde_json::from_str(&valid).unwrap();
            reply["Table"].as_object_mut().unwrap().remove("TableId");
            reply["TableId"] = json!(TABLE_ID);
            reply["Table"]["TableDescription"] = json!({ "TableId": TABLE_ID });
            reply.to_string()
        }),
        (200, {
            let mut table: Value = serde_json::from_str(&valid).unwrap();
            let members = table["Table"].as_object_mut().unwrap();
            members.remove("TableId");
            for member in [
                "TableName",
                "TableArn",
                "TableStatus",
                "LatestStreamArn",
                "LatestStreamLabel",
            ] {
                members.insert(member.to_owned(), json!(TABLE_ID));
            }
            table.to_string()
        }),
        (
            200,
            described(&json!({ "KeySchema": [
                { "AttributeName": "pk", "KeyType": "HASH" },
                { "AttributeName": "wid", "KeyType": "RANGE" },
            ]})),
        ),
        (
            200,
            described(&json!({ "KeySchema": [{ "AttributeName": "wid", "KeyType": "HASH" }] })),
        ),
        (
            200,
            described(&json!({ "KeySchema": [{ "AttributeName": "pk", "KeyType": "RANGE" }] })),
        ),
        (
            200,
            described(
                &json!({ "AttributeDefinitions": [{ "AttributeName": "pk", "AttributeType": "N" }] }),
            ),
        ),
        (200, described(&json!({ "AttributeDefinitions": null }))),
        (200, described(&json!({ "KeySchema": null }))),
        (200, {
            let mut table: Value = serde_json::from_str(&valid).unwrap();
            table["Table"].as_object_mut().unwrap().remove("KeySchema");
            table.to_string()
        }),
        (200, described(&json!({ "KeySchema": [] }))),
        (200, described(&json!({ "AttributeDefinitions": [] }))),
        (
            200,
            described(
                &json!({ "AttributeDefinitions": [{ "AttributeName": "gsi", "AttributeType": "S" }] }),
            ),
        ),
        (
            200,
            described(&json!({ "AttributeDefinitions": [
                { "AttributeName": "pk", "AttributeType": "S" },
                { "AttributeName": "pk", "AttributeType": "N" },
            ]})),
        ),
        (
            200,
            described(&json!({ "Replicas": [{ "RegionName": "us-west-2" }] })),
        ),
        (200, described(&json!({ "Replicas": {} }))),
        (200, {
            let mut table: Value = serde_json::from_str(&valid).unwrap();
            table["Item"] = image("ver", &json!({ "N": "4" }));
            table.to_string()
        }),
    ];
    for (status, body) in replies {
        let fake = FakeTable::new();
        fake.plant(Plant::Reply {
            apply: false,
            status,
            body: body.clone(),
        });
        let opened = Table::open_with(store_client(fake.clone(), "fake", DEADLINE), NAME, || {
            panic!("a refused reply draws no nonce")
        });
        assert_eq!(opened.err(), Some(OpenError::Reply), "{status} {body}");
        assert_eq!(fake.requests().len(), 1, "{status} {body}: one request");
    }
    let indexed = described(&json!({
        "AttributeDefinitions": [
            { "AttributeName": "gsi", "AttributeType": "S" },
            { "AttributeName": "pk", "AttributeType": "S", "Extra": 1 },
        ],
        "KeySchema": [{ "AttributeName": "pk", "KeyType": "HASH", "Extra": 1 }],
        "Replicas": [],
    }));
    let upper = described(&json!({ "TableId": TABLE_ID.to_uppercase() }));
    for body in [valid, indexed, upper] {
        let fake = FakeTable::new();
        fake.plant(Plant::Reply {
            apply: false,
            status: 200,
            body: body.clone(),
        });
        let opened = Table::open(store_client(fake, "fake", DEADLINE), NAME);
        assert_eq!(
            opened.map(|table| table.namespace()),
            Ok(Namespace::new(super::uuid(TABLE_ID).unwrap()).unwrap()),
            "{body}"
        );
    }
}

#[test]
fn open_takes_its_nonce_from_the_draw_after_the_reply_checks() {
    let fake = FakeTable::new();
    let failed = Table::open_with(store_client(fake.clone(), "fake", DEADLINE), NAME, || {
        Err(EntropyError::Unavailable { code: 5 })
    });
    assert_eq!(
        failed.err(),
        Some(OpenError::Entropy(EntropyError::Unavailable { code: 5 }))
    );
    assert_eq!(
        fake.requests().len(),
        1,
        "one DescribeTable before the draw"
    );

    let drawn = [
        0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0, 0, 0, 0, 0, 0, 0, 9,
    ];
    let fake = FakeTable::new();
    let mut table = Table::open_with(store_client(fake.clone(), "fake", DEADLINE), NAME, || {
        Ok(drawn)
    })
    .unwrap();
    table.write("shard#7", &Write::Create(Vec::new())).unwrap();
    let wid = fake.commits().pop().unwrap().wid;
    assert_eq!(
        wid,
        [
            0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0, 0, 0, 0, 0, 0, 0, 0
        ]
    );
}

#[test]
fn get_reads_strongly_and_returns_the_stored_item_or_none() {
    let fake = FakeTable::new();
    fake.seed("shard#7", 3, b"record", [9; 16]);
    let mut table = opened(&fake);
    assert_eq!(
        table.get("shard#7"),
        Ok(Some(Item {
            version: Version::new(3).unwrap(),
            value: b"record".to_vec()
        }))
    );
    assert_eq!(table.get("shard#8"), Ok(None));
    let reads: Vec<Value> = fake
        .requests()
        .into_iter()
        .filter(|(action, _)| action == "GetItem")
        .map(|(_, body)| body)
        .collect();
    assert_eq!(
        reads,
        [
            json!({ "TableName": NAME, "Key": { "pk": { "S": "shard#7" } }, "ConsistentRead": true }),
            json!({ "TableName": NAME, "Key": { "pk": { "S": "shard#8" } }, "ConsistentRead": true }),
        ]
    );
}

#[test]
fn each_record_kind_is_stored_and_read_under_its_pk() {
    let fake = FakeTable::new();
    let mut store = Dynamo(opened(&fake));
    let kinds = [
        (Key::Shard(shard()), "shard#7"),
        (
            Key::Volume(VolumeId::new("vol-0a").unwrap()),
            "volume#vol-0a",
        ),
        (Key::Page(shard(), 3), "page#7#3"),
        (Key::Standbys(Zone(2)), "standbys#2"),
        (Key::Replacement(shard()), "replacement#7"),
    ];
    for (key, pk) in &kinds {
        let value = pk.as_bytes().to_vec();
        assert_eq!(
            store.write(key, &Write::Create(value.clone())),
            Outcome::Committed(Version::FIRST),
            "{pk}"
        );
        let stored = fake.item(pk).map(|item| item["pk"].clone());
        assert_eq!(stored, Some(json!({ "S": pk })), "an item under {pk}");
        let version = Version::FIRST;
        assert_eq!(store.read(key), Ok(Some(Item { version, value })), "{pk}");
    }
    let stored: Vec<String> = fake
        .commits()
        .into_iter()
        .map(|commit| commit.key)
        .collect();
    assert_eq!(stored, kinds.map(|(_, pk)| pk), "one item per record");
}

#[test]
fn a_second_create_of_one_key_fails_its_condition_with_one_request_each() {
    let fake = FakeTable::new();
    let mut store = Dynamo(opened(&fake));
    let key = Key::Shard(shard());
    assert_eq!(
        store.write(&key, &Write::Create(b"one".to_vec())),
        Outcome::Committed(Version::FIRST)
    );
    assert_eq!(fake.requests().len(), 2, "DescribeTable, then one PutItem");
    assert_eq!(
        store.write(&key, &Write::Create(b"two".to_vec())),
        Outcome::NotCommitted(Refusal::Condition)
    );
    assert_eq!(fake.requests().len(), 3);
    assert_eq!(fake.commits().len(), 1);
    let exact = Write::Exact {
        expect: Version::FIRST,
        value: Vec::new(),
    };
    assert_eq!(
        store.write(&Key::Shard(Shard::new(8).unwrap()), &exact),
        Outcome::NotCommitted(Refusal::Condition),
        "an exact write to an absent item fails its condition"
    );
}

#[test]
fn an_exact_write_conditions_on_its_version_and_commits_the_next() {
    let fake = FakeTable::new();
    fake.seed("shard#7", 4, b"old", [9; 16]);
    let mut table = opened(&fake);
    let write = Write::Exact {
        expect: Version::new(4).unwrap(),
        value: b"new".to_vec(),
    };
    assert_eq!(table.write("shard#7", &write), Ok(Version::new(5).unwrap()));
    let (_, body) = fake.requests().pop().unwrap();
    assert_eq!(body["ConditionExpression"], "ver = :expect");
    assert_eq!(
        body["ExpressionAttributeValues"],
        json!({ ":expect": { "N": "4" } })
    );
    assert_eq!(body["Item"]["ver"], json!({ "N": "5" }));
    assert_eq!(body["ReturnValues"], "ALL_OLD");
    assert_eq!(fake.item("shard#7").unwrap()["ver"], json!({ "N": "5" }));
}

#[test]
fn each_write_request_carries_the_nonce_and_its_own_count() {
    let fake = FakeTable::new();
    let mut table = opened(&fake);
    let nonce = table.nonce;
    let rejected = Err(Fault::Error("ValidationException".into()));
    let last = Write::Exact {
        expect: Version::new(u64::MAX).unwrap(),
        value: Vec::new(),
    };
    assert_eq!(table.write("a", &last), rejected, "an overflowing version");
    assert_eq!(
        table.write("a", &Write::Create(vec![0; ITEM_BYTES])),
        rejected,
        "an oversized value"
    );
    table.write("a", &Write::Create(Vec::new())).unwrap();
    assert_eq!(
        table.write("a", &Write::Create(Vec::new())),
        Err(Fault::Error(CONDITION_FAILED.into()))
    );
    table.get("a").unwrap();
    fake.plant(Plant::Lose { apply: false });
    assert_eq!(
        table.write("b", &Write::Create(Vec::new())),
        Err(Fault::Transport)
    );
    table.write("b", &Write::Create(Vec::new())).unwrap();
    let wids: Vec<Vec<u8>> = fake
        .requests()
        .iter()
        .filter(|(action, _)| action == "PutItem")
        .map(|(_, body)| {
            STANDARD
                .decode(body["Item"]["wid"]["B"].as_str().unwrap())
                .unwrap()
        })
        .collect();
    let expected: Vec<Vec<u8>> = (0..4u64)
        .map(|count| [nonce.as_slice(), &count.to_be_bytes()].concat())
        .collect();
    assert_eq!(wids, expected, "rejected writes take no count");
    assert_ne!(opened(&fake).nonce, nonce, "each table draws its own nonce");

    let fake = FakeTable::new();
    let mut table = opened(&fake);
    table.writes = u64::MAX - 1;
    table.write("c", &Write::Create(Vec::new())).unwrap();
    assert_eq!(
        fake.commits().pop().unwrap().wid[8..],
        (u64::MAX - 1).to_be_bytes(),
        "the last count"
    );
    assert_eq!(
        table.write("d", &Write::Create(Vec::new())),
        rejected,
        "every count used"
    );
    assert_eq!(
        fake.requests().len(),
        2,
        "the exhausted write sends nothing"
    );
}

#[test]
fn a_lost_reply_after_a_commit_is_unknown_and_adopts_nothing() {
    let fake = seeded();
    let log = Log::default();
    let mut owner = logged(&fake, &log);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let before = log.load().unwrap();
    let sent = fake.requests().len();
    fake.plant(Plant::Lose { apply: true });
    assert_eq!(owner.bump(&read), Err(StoreError::Unknown));
    assert_eq!(fake.requests().len(), sent + 1, "one request");
    assert_eq!(log.load().unwrap(), before, "nothing adopted");
    assert_eq!(attempts(&fake), 1, "the next read shows the commit");
}

#[test]
fn unknown_outcomes_adopt_nothing() {
    let internal = r#"{"__type":"com.amazonaws.dynamodb.v20120810#InternalServerError"}"#;
    let refused = format!(r#"{{"__type":"{CONDITION_FAILED}"}}"#);
    let coded = |apply, status, body: &str| Plant::Reply {
        apply,
        status,
        body: body.to_owned(),
    };
    let get_shaped = json!({ "Item": image("ver", &json!({ "N": "1" })) }).to_string();
    for (plant, commits) in [
        (Plant::Lose { apply: true }, true),
        (Plant::Lose { apply: false }, false),
        (coded(true, 500, internal), true),
        (coded(false, 500, internal), false),
        (coded(true, 500, &refused), true),
        (coded(false, 200, &get_shaped), false),
    ] {
        let fake = seeded();
        let log = Log::default();
        let mut first = logged(&fake, &log);
        let read = first.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let before = log.load().unwrap();
        let commits_before = fake.commits().len();
        fake.plant(plant.clone());
        assert_eq!(first.bump(&read), Err(StoreError::Unknown), "{plant:?}");
        assert_eq!(log.load().unwrap(), before, "{plant:?}: nothing adopted");
        assert_eq!(
            fake.commits().len(),
            commits_before + usize::from(commits),
            "{plant:?}"
        );
        let mut second = over(&fake);
        let current = second.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let bumped = second.bump(&current).unwrap();
        assert_eq!(
            bumped.attempt(),
            u32::from(commits),
            "{plant:?}: the second attempt's own n"
        );
    }
}

#[test]
fn contract_arms_adopt_only_acknowledged_values() {
    let key = Key::Shard(shard());

    let fake = seeded();
    let mut owner = over(&fake);
    let read = owner.read::<ShardRecord>(key).unwrap();
    let commits = fake.commits().len();
    fake.plant(Plant::Duplicate);
    let bumped = owner.bump(&read).unwrap();
    assert_eq!(bumped.attempt(), 0);
    assert_eq!(attempts(&fake), 1);
    assert_eq!(fake.commits().len(), commits + 1, "one commit");
    let redeliveries = fake.redeliveries();
    assert_eq!(redeliveries.len(), 1, "one second delivery");
    let (status, body) = &redeliveries[0];
    assert_eq!(*status, 400);
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap()["__type"],
        CONDITION_FAILED,
        "the second delivery fails its condition"
    );

    let fake = seeded();
    let mut owner = over(&fake);
    let read = owner.read::<ShardRecord>(key).unwrap();
    fake.plant(Plant::Lose { apply: false });
    assert_eq!(
        owner.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Unavailable)
    );
    fake.plant(Plant::Lose { apply: false });
    assert_eq!(owner.bump(&read), Err(StoreError::Unknown));
    assert_eq!(attempts(&fake), 0, "an unavailable store commits nothing");

    let put_shaped = json!({ "Attributes": image("ver", &json!({ "N": "1" })) }).to_string();
    let fake = seeded();
    let mut marked = over(&fake);
    marked.read::<ShardRecord>(key).unwrap();
    for client in [&mut marked, &mut over(&fake)] {
        fake.plant(Plant::Reply {
            apply: false,
            status: 200,
            body: put_shaped.clone(),
        });
        assert_eq!(
            client.read::<ShardRecord>(key).map(drop),
            Err(StoreError::Unavailable),
            "a PutItem reply to a read"
        );
        assert!(client.read::<ShardRecord>(key).is_ok(), "still admitted");
    }

    let fake = seeded();
    let (mut a, mut b) = (over(&fake), over(&fake));
    let stale = a.read::<ShardRecord>(key).unwrap();
    let current = b.read::<ShardRecord>(key).unwrap();
    b.bump(&current).unwrap();
    let before = (fake.item("shard#7"), fake.commits());
    assert_eq!(
        a.replace(&stale, *stale.value()).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(
        (fake.item("shard#7"), fake.commits()),
        before,
        "a stale replacement leaves the item as it was"
    );
}

#[test]
fn a_misreported_old_version_regresses_and_withdraws_the_client() {
    let key = Key::Shard(shard());
    let misreport = |ver: u64| Plant::Reply {
        apply: true,
        status: 200,
        body: json!({ "Attributes": {
            "pk": { "S": "shard#7" },
            "ver": { "N": ver.to_string() },
            "val": { "B": "" },
            "wid": { "B": "AAAAAAAAAAAAAAAAAAAAAA==" },
        }})
        .to_string(),
    };
    let fake = FakeTable::new();
    let mut creator = over(&fake);
    fake.plant(misreport(1));
    assert_eq!(
        creator.create(key, record()).map(drop),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    assert_eq!(
        fake.item("shard#7").unwrap()["ver"],
        json!({ "N": "1" }),
        "the create committed"
    );
    assert_eq!(
        creator.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Withdrawn)
    );

    let no_old_item = Plant::Reply {
        apply: true,
        status: 200,
        body: "{}".into(),
    };
    for (name, offset) in [
        ("ahead", Some(5)),
        ("behind", Some(-1)),
        ("no old item", None),
    ] {
        let fake = seeded();
        let mut owner = over(&fake);
        let current = owner.read::<ShardRecord>(key).unwrap();
        owner.bump(&current).unwrap();
        let read = owner.read::<ShardRecord>(key).unwrap();
        let mut writer = over(&fake);
        fake.plant(match offset {
            Some(offset) => misreport(read.version().get().checked_add_signed(offset).unwrap()),
            None => no_old_item.clone(),
        });
        assert_eq!(
            writer.replace(&read, *read.value()).map(drop),
            Err(StoreError::Regression(Regression::Value(key))),
            "{name}"
        );
        assert_eq!(
            fake.item("shard#7").unwrap()["ver"],
            json!({ "N": "3" }),
            "{name}: the replacement committed"
        );
        assert_eq!(
            writer.read::<ShardRecord>(key).map(drop),
            Err(StoreError::Withdrawn),
            "{name}"
        );
    }
}

#[test]
fn a_create_at_a_version_the_watermark_holds_regresses_and_withdraws_the_client() {
    let page = Key::Page(shard(), 1);
    let log = Log::default();
    logged(&FakeTable::new(), &log)
        .create(page, CoveragePage::default())
        .unwrap();
    // The log holds a mark for the page and this table holds no item, so the
    // page's create commits at version 1, which the watermark already holds.
    let emptied = FakeTable::new();
    let mut host = logged(&emptied, &log);
    assert_eq!(
        host.create_shard(record()).map(drop),
        Err(StoreError::Regression(Regression::Value(page)))
    );
    assert_eq!(
        emptied.item("page#7#1").unwrap()["ver"],
        json!({ "N": "1" }),
        "the page's create committed"
    );
    assert_eq!(emptied.item("shard#7"), None, "no shard record follows");
    assert_eq!(
        host.read::<CoveragePage>(page).map(drop),
        Err(StoreError::Withdrawn)
    );
}

#[test]
fn items_within_the_size_limit_commit_and_larger_ones_are_rejected() {
    let fake = seeded();
    let mut owner = over(&fake);
    let key = Key::Page(shard(), 1);
    let read = owner.read::<CoveragePage>(key).unwrap();
    let fits = CoveragePage {
        entries: (0..390 * 1024).map(|i: u32| (i % 251) as u8).collect(),
        ..read.value().clone()
    };
    let committed = owner.replace(&read, fits).unwrap();
    let sent = fake.requests().len();
    let mut over_limit = committed.value().clone();
    over_limit.entries.resize(ITEM_BYTES, 7);
    assert_eq!(
        owner.replace(&committed, over_limit).map(drop),
        Err(StoreError::Refused(Refusal::Rejected))
    );
    assert_eq!(fake.requests().len(), sent, "rejected before sending");
    let unchanged = owner.read::<CoveragePage>(key).unwrap();
    assert_eq!(unchanged.version(), committed.version());
    assert_eq!(unchanged.value(), committed.value());

    let page_key = "page#7#1";
    for (key, text) in [(Key::Shard(shard()), "shard#7"), (key, page_key)] {
        let budget = ITEM_LIMIT - ("pkvervalwid".len() + text.len() + 11 + 16);
        let value: Vec<u8> = (0..budget).map(|i| (i % 251) as u8).collect();
        let fake = FakeTable::new();
        assert_eq!(
            Dynamo(opened(&fake)).write(&key, &Write::Create(value.clone())),
            Outcome::Committed(Version::FIRST),
            "{text}: a {budget}-byte value"
        );
        assert_eq!(fake.requests().len(), 2, "{text}");
        let stored = fake.item(text).unwrap();
        assert_eq!(stored["ver"], json!({ "N": "1" }), "{text}");
        assert_eq!(
            stored["val"],
            json!({ "B": STANDARD.encode(&value) }),
            "{text}"
        );

        let fake = FakeTable::new();
        assert_eq!(
            Dynamo(opened(&fake)).write(&key, &Write::Create(vec![0; budget + 1])),
            Outcome::NotCommitted(Refusal::Rejected),
            "{text}: one byte over"
        );
        assert_eq!(fake.requests().len(), 1, "{text}: rejected before sending");
        assert_eq!(fake.item(text), None, "{text}");

        let fake = FakeTable::new();
        fake.seed(text, u64::MAX - 1, b"old", [9; 16]);
        let at_last = Write::Exact {
            expect: Version::new(u64::MAX - 1).unwrap(),
            value: value.clone(),
        };
        assert_eq!(
            Dynamo(opened(&fake)).write(&key, &at_last),
            Outcome::Committed(Version::new(u64::MAX).unwrap()),
            "{text}: a budget-sized value fits at the largest version"
        );
        let item = fake.item(text).unwrap();
        assert_eq!(item["ver"], json!({ "N": u64::MAX.to_string() }), "{text}");
        assert_eq!(
            item["val"],
            json!({ "B": STANDARD.encode(&value) }),
            "{text}"
        );
        for envelope in ["Item", "Attributes"] {
            let reply = json!({ envelope: item }).to_string();
            assert!(
                reply.len() <= DYNAMODB.body_cap,
                "{text} {envelope}: a {}-byte reply",
                reply.len()
            );
        }
    }

    let fake = FakeTable::new();
    let mut table = opened(&fake);
    let long = "k".repeat(ITEM_LIMIT);
    for write in [
        Write::Create(Vec::new()),
        Write::Exact {
            expect: Version::FIRST,
            value: Vec::new(),
        },
    ] {
        assert_eq!(
            table.write(&long, &write),
            Err(Fault::Error("ValidationException".into())),
            "an empty value under a key that fills the item"
        );
    }
    assert_eq!(fake.requests().len(), 1, "no PutItem");
    table.write("shard#7", &Write::Create(Vec::new())).unwrap();
    assert_eq!(
        fake.commits().pop().unwrap().wid[8..],
        0u64.to_be_bytes(),
        "the rejected writes took no count"
    );

    let fake = FakeTable::new();
    fake.set_limit(64);
    assert_eq!(
        Dynamo(opened(&fake)).write(&key, &Write::Create(vec![0; 64])),
        Outcome::NotCommitted(Refusal::Rejected),
        "the table's own size refusal"
    );
    assert!(fake.commits().is_empty());
    assert_eq!(fake.item(page_key), None);
}

#[test]
fn a_shard_whose_page_cap_passes_the_table_s_budget_for_a_page_key_is_refused_with_no_request() {
    let capped = |pages: u16, cap: u32| ShardRecord {
        pages: NonZeroU16::new(pages).unwrap(),
        page_cap: NonZeroU32::new(cap).unwrap(),
        ..record()
    };
    let rows = [
        ("the budget of `page#7#1`", capped(2, 409_554), None),
        ("a byte above it", capped(2, 409_555), Some(409_554)),
        (
            "the simulated class's limit",
            capped(2, 409_600),
            Some(409_554),
        ),
        (
            "the budget of `page#7#1` beside the key `page#7#10`",
            capped(11, 409_554),
            Some(409_553),
        ),
        ("the budget of `page#7#10`", capped(11, 409_553), None),
    ];
    for (what, record, limit) in rows {
        let cap = record.page_cap.get();
        let last = Key::Page(shard(), record.pages.get() - 1);
        let fake = FakeTable::new();
        let full = Write::Create(vec![0; usize::try_from(cap).unwrap()]);
        let held = Dynamo(opened(&fake)).write(&last, &full);
        assert_eq!(
            held == Outcome::Committed(Version::FIRST),
            limit.is_none(),
            "{what}: the table's answer to a value of {cap} bytes is {held:?}"
        );
        let fake = FakeTable::new();
        let created = over(&fake).create_shard(record);
        let created = created.map(|read| *read.value());
        let Some(limit) = limit else {
            assert_eq!(created, Ok(record), "{what}");
            continue;
        };
        let refusal = CodecError::PageCap {
            cap: u64::from(cap),
            limit,
        };
        assert_eq!(created, Err(StoreError::Codec(refusal)), "{what}");
        assert_eq!(fake.requests().len(), 1, "{what}: the open's alone");
    }
}

fn put(fake: &FakeTable, body: &Value) -> (u16, Value) {
    send(fake, "PutItem", &body.to_string())
}

fn send(fake: &FakeTable, action: &str, body: &str) -> (u16, Value) {
    let headers = [(
        "x-amz-target".to_owned(),
        format!("DynamoDB_20120810.{action}"),
    )];
    let reply = fake
        .send(
            &Request {
                host: "fake",
                headers: &headers,
                body: body.as_bytes(),
                body_cap: CAP,
            },
            Instant::now(),
        )
        .unwrap();
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

#[test]
fn the_fake_table_sizes_items_by_its_rule_and_refuses_what_it_cannot_size() {
    let create = |item: Value| {
        json!({
            "TableName": NAME,
            "Item": item,
            "ConditionExpression": "attribute_not_exists(pk)",
            "ReturnValues": "ALL_OLD",
        })
    };
    let validation = "com.amazon.coral.validate#ValidationException";
    for limit in [None, Some(usize::MAX)] {
        for val in [json!({ "B": "!" }), json!({ "BOOL": true })] {
            let fake = FakeTable::new();
            if let Some(limit) = limit {
                fake.set_limit(limit);
            }
            let (status, reply) = put(&fake, &create(image("val", &val)));
            assert_eq!(status, 400, "{val} {limit:?}");
            assert_eq!(reply["__type"], validation, "{val} {limit:?}");
            assert!(fake.commits().is_empty(), "{val} {limit:?}");
            assert_eq!(fake.item("shard#7"), None, "{val} {limit:?}");
        }
    }
    for (length, fits) in [(409_555, true), (409_556, false)] {
        let fake = FakeTable::new();
        let item = json!({
            "pk": { "S": "shard#7" },
            "ver": { "N": u64::MAX.to_string() },
            "val": { "B": STANDARD.encode(vec![1; length]) },
            "wid": { "B": STANDARD.encode([2; 16]) },
        });
        let (status, reply) = put(&fake, &create(item));
        if fits {
            assert_eq!((status, fake.commits().len()), (200, 1), "{length}");
        } else {
            assert_eq!(status, 400, "{length}");
            assert_eq!(reply["__type"], validation, "{length}");
            assert!(fake.commits().is_empty(), "{length}");
            assert_eq!(fake.item("shard#7"), None, "{length}");
        }
    }
}

#[test]
fn the_fake_table_returns_the_old_item_only_when_the_request_asks_for_all_old() {
    let replace = |returns: Option<&str>| {
        let fake = FakeTable::new();
        fake.seed("shard#7", 4, b"record", [9; 16]);
        let old = fake.item("shard#7").unwrap();
        let mut body = json!({
            "TableName": NAME,
            "Item": image("ver", &json!({ "N": "5" })),
            "ConditionExpression": "ver = :expect",
            "ExpressionAttributeValues": { ":expect": { "N": "4" } },
        });
        if let Some(returns) = returns {
            body["ReturnValues"] = json!(returns);
        }
        let (status, reply) = put(&fake, &body);
        assert_eq!(status, 200, "{returns:?}");
        (reply, old)
    };
    let (reply, old) = replace(Some("ALL_OLD"));
    assert_eq!(reply, json!({ "Attributes": old }));
    for returns in [None, Some("NONE")] {
        assert_eq!(replace(returns).0, json!({}), "{returns:?}");
    }
}

#[test]
fn the_fake_table_refuses_an_oversized_replacement_and_keeps_the_item() {
    let fake = FakeTable::new();
    fake.seed("shard#7", 4, b"record", [9; 16]);
    let before = (fake.item("shard#7"), fake.commits());
    fake.set_limit(64);
    let body = json!({
        "TableName": NAME,
        "Item": image("val", &json!({ "B": STANDARD.encode([7; 64]) })),
        "ConditionExpression": "ver = :expect",
        "ExpressionAttributeValues": { ":expect": { "N": "4" } },
        "ReturnValues": "ALL_OLD",
    });
    let (status, reply) = put(&fake, &body);
    assert_eq!(status, 400);
    assert_eq!(
        reply["__type"],
        "com.amazon.coral.validate#ValidationException"
    );
    assert_eq!((fake.item("shard#7"), fake.commits()), before);
}

type Seen = (Vec<(String, String)>, Value);

struct Replay {
    status: u16,
    body: Vec<u8>,
    seen: Mutex<Vec<Seen>>,
}

impl Replay {
    fn new(status: u16, body: &str) -> Self {
        Self {
            status,
            body: body.as_bytes().to_vec(),
            seen: Mutex::default(),
        }
    }

    fn sent(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

impl Wire for &Replay {
    fn send(&self, request: &Request<'_>, _deadline: Instant) -> Result<Reply, Lost> {
        self.seen.lock().unwrap().push((
            request.headers.to_vec(),
            serde_json::from_slice(request.body).unwrap(),
        ));
        Ok(Reply {
            status: self.status,
            body: self.body.clone(),
        })
    }
}

fn fixtures() -> Vec<Value> {
    serde_json::from_str(include_str!("dynamo_replay.json")).unwrap()
}

#[test]
fn each_transcribed_exchange_builds_its_request_and_maps_its_reply() {
    let cases = fixtures();
    let exact = Write::Exact {
        expect: Version::new(4).unwrap(),
        value: b"record".to_vec(),
    };
    let create = Write::Create(b"record".to_vec());
    let code = |name: &str| format!("com.amazonaws.dynamodb.v20120810#{name}");
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let response = case["response"]
            .as_object()
            .unwrap_or_else(|| panic!("{name}: a response object"));
        let status = u16::try_from(case["status"].as_u64().unwrap()).unwrap();
        let body = Value::Object(response.clone()).to_string();
        let replay = Replay::new(status, &body);
        let second = Replay::new(status, &body);
        let key = Key::Shard(shard());
        let mut table = table_at(&replay, "fake", DEADLINE);
        let mut store = Dynamo(table_at(&second, "fake", DEADLINE));
        match name {
            "describe-table" => {
                let table = Table::open(store_client(&replay, "fake", DEADLINE), NAME).unwrap();
                assert_eq!(
                    table.namespace(),
                    Namespace::new(super::uuid(TABLE_ID).unwrap()).unwrap()
                );
            }
            "get-item" => assert_eq!(
                Dynamo(table).read(&key),
                Ok(Some(Item {
                    version: Version::new(3).unwrap(),
                    value: b"record".to_vec()
                }))
            ),
            "get-item-absent" => assert_eq!(Dynamo(table).read(&key), Ok(None)),
            "get-item-throttled" => {
                assert_eq!(
                    table.get("shard#7"),
                    Err(Fault::Error(code("ThrottlingException")))
                );
                assert_eq!(store.read(&key), Err(Unavailable));
                assert_eq!(second.sent(), 1, "{name}: one request through the store");
            }
            "put-item-create" => assert_eq!(
                Dynamo(table).write(&key, &create),
                Outcome::Committed(Version::FIRST)
            ),
            "put-item-exact" => assert_eq!(
                Dynamo(table).write(&key, &exact),
                Outcome::Committed(Version::new(5).unwrap())
            ),
            "put-item-of-a-call" => assert_eq!(
                Dynamo(table).write_all(&[(key, exact.clone())]),
                [Outcome::Committed(Version::new(5).unwrap())]
            ),
            "conditional-check-failed" => assert_eq!(
                Dynamo(table).write(&key, &exact),
                Outcome::NotCommitted(Refusal::Condition)
            ),
            "validation-item-size" => assert_eq!(
                Dynamo(table).write(&key, &create),
                Outcome::NotCommitted(Refusal::Rejected)
            ),
            "access-denied" => assert_eq!(
                Dynamo(table).write(&key, &create),
                Outcome::NotCommitted(Refusal::Denied)
            ),
            "throttling" => {
                let expected = code("ThrottlingException");
                let sentence = "a write the store refuses for its request rate is throttled";
                assert_eq!(classify(&expected), Outcome::Throttled, "{sentence}");
                assert_eq!(
                    table.write("shard#7", &create),
                    Err(Fault::Error(expected)),
                    "{name}"
                );
                assert_eq!(store.write(&key, &create), Outcome::Throttled, "{sentence}");
                assert_eq!(second.sent(), 1, "{name}: one request through the store");
            }
            "provisioned-throughput-exceeded" => {
                let expected = code("ProvisionedThroughputExceededException");
                let sentence =
                    "a write the store refuses for its provisioned capacity is throttled";
                assert_eq!(classify(&expected), Outcome::Throttled, "{sentence}");
                assert_eq!(
                    table.write("shard#7", &create),
                    Err(Fault::Error(expected)),
                    "{name}"
                );
                assert_eq!(store.write(&key, &create), Outcome::Throttled, "{sentence}");
                assert_eq!(second.sent(), 1, "{name}: one request through the store");
            }
            "internal-server-error" => {
                assert_eq!(status, 500);
                assert_eq!(response["__type"], code("InternalServerError"));
                assert_eq!(table.write("shard#7", &create), Err(Fault::Transport));
                assert_eq!(store.write(&key, &create), Outcome::Unknown);
                assert_eq!(second.sent(), 1, "{name}: one request through the store");
            }
            other => panic!("no expectation for {other}"),
        }
        let seen = replay.seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "{name}: one request");
        let (headers, body) = &seen[0];
        let header = |wanted: &str| {
            headers
                .iter()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(
            header("x-amz-target"),
            Some(format!(
                "DynamoDB_20120810.{}",
                case["action"].as_str().unwrap()
            )),
            "{name}"
        );
        assert_eq!(
            header("content-type").as_deref(),
            Some("application/x-amz-json-1.0"),
            "{name}"
        );
        assert!(header("authorization").is_some(), "{name}: signed");
        assert_eq!(body, &case["request"], "{name}");
    }
    let names: BTreeSet<&str> = cases
        .iter()
        .map(|case| case["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), cases.len(), "each name once");
    assert_eq!(
        names,
        BTreeSet::from([
            "access-denied",
            "conditional-check-failed",
            "describe-table",
            "get-item",
            "get-item-absent",
            "get-item-throttled",
            "internal-server-error",
            "provisioned-throughput-exceeded",
            "put-item-create",
            "put-item-exact",
            "put-item-of-a-call",
            "throttling",
            "validation-item-size",
        ])
    );
}

#[test]
fn the_fake_table_answers_each_transcribed_request_it_models() {
    let skipped = BTreeSet::from([
        "access-denied",
        "get-item-throttled",
        "internal-server-error",
        "provisioned-throughput-exceeded",
        "throttling",
    ]);
    let wid = |item: &Value| -> [u8; 16] {
        STANDARD
            .decode(item["wid"]["B"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap()
    };
    let mut modeled = BTreeSet::new();
    let cases = fixtures();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        if skipped.contains(name) {
            continue;
        }
        let response = &case["response"];
        let fake = FakeTable::new();
        match name {
            "get-item" => fake.seed("shard#7", 3, b"record", wid(&response["Item"])),
            "put-item-exact" => fake.seed("shard#7", 4, b"record", wid(&response["Attributes"])),
            "put-item-of-a-call" => fake.seed("shard#7", 4, b"record", [9; 16]),
            "conditional-check-failed" => fake.seed("shard#7", 5, b"record", [0; 16]),
            "validation-item-size" => fake.set_limit(8),
            _ => {}
        }
        let body = case["request"].to_string();
        let before = (fake.item("shard#7"), fake.commits());
        let (status, answer) = send(&fake, case["action"].as_str().unwrap(), &body);
        assert_eq!(u64::from(status), case["status"], "{name}");
        if status != 200 {
            assert_eq!(
                (fake.item("shard#7"), fake.commits()),
                before,
                "{name}: a refusal leaves the table as it was"
            );
        }
        if name == "describe-table" {
            for field in ["TableId", "KeySchema", "AttributeDefinitions"] {
                assert_eq!(
                    answer["Table"][field], response["Table"][field],
                    "{name}: {field}"
                );
            }
        } else if status == 200 {
            assert_eq!(&answer, response, "{name}");
        } else {
            assert_eq!(answer["__type"], response["__type"], "{name}");
        }
        modeled.insert(name);
    }
    assert_eq!(
        modeled,
        BTreeSet::from([
            "conditional-check-failed",
            "describe-table",
            "get-item",
            "get-item-absent",
            "put-item-create",
            "put-item-exact",
            "put-item-of-a-call",
            "validation-item-size",
        ])
    );
}

#[test]
fn only_a_wholly_parsed_success_commits_and_every_other_reply_is_a_transport_fault() {
    let item = |field: &str, value: Value| json!({ "Item": image(field, &value) }).to_string();
    let reads = [
        (200, "{\"Item\":".to_owned()),
        (200, "[]".to_owned()),
        (200, "{}x".to_owned()),
        (200, String::new()),
        (200, "x{}".to_owned()),
        (200, "\u{feff}{}".to_owned()),
        (200, r#"{"Item":null}"#.to_owned()),
        (200, r#"{"ConsumedCapacity":{}}"#.to_owned()),
        (200, format!("{}x", item("ver", json!({ "N": "4" })))),
        (200, format!("x{}", item("ver", json!({ "N": "4" })))),
        (200, item("ver", json!({ "N": "0" }))),
        (200, item("ver", json!({ "N": "03" }))),
        (200, item("ver", json!({ "N": "+4" }))),
        (200, item("ver", json!({ "N": " 4" }))),
        (200, item("ver", json!({ "N": "4 " }))),
        (200, item("ver", json!({ "N": "18446744073709551616" }))),
        (200, item("ver", json!({ "S": "4" }))),
        (200, item("pk", json!({ "S": "shard#70" }))),
        (200, item("pk", json!({ "S": "shard#" }))),
        (200, item("val", json!({ "S": "cmVjb3Jk" }))),
        (204, "{}".to_owned()),
        (299, item("ver", json!({ "N": "4" }))),
        (
            399,
            r#"{"__type":"com.amazonaws.dynamodb.v20120810#ThrottlingException"}"#.to_owned(),
        ),
        (200, item("val", json!({ "B": "not base64!" }))),
        (200, json!({ "Item": without("val") }).to_string()),
        (
            200,
            json!({ "__type": null, "Item": image("ver", &json!({ "N": "4" })) }).to_string(),
        ),
        (400, r#"{"__type":7}"#.to_owned()),
        (200, item("pk", json!({ "S": "shard#8" }))),
        (
            200,
            json!({ "Attributes": image("ver", &json!({ "N": "4" })) }).to_string(),
        ),
        (200, described(&json!({}))),
        (
            200,
            r#"{"__type":"com.amazonaws.dynamodb.v20120810#InternalServerError"}"#.to_owned(),
        ),
        (201, "{}".to_owned()),
        (307, "{}".to_owned()),
        (
            307,
            r#"{"__type":"com.amazonaws.dynamodb.v20120810#ThrottlingException"}"#.to_owned(),
        ),
        (400, "{\"message\":\"no code\"}".to_owned()),
        (
            400,
            r#"{"message":"The conditional request failed"}"#.to_owned(),
        ),
        (200, r#"{"__type":""}"#.to_owned()),
        (200, r#"{"__type":null}"#.to_owned()),
        (
            200,
            json!({ "__type": "", "Item": image("ver", &json!({ "N": "4" })) }).to_string(),
        ),
        (400, "{\"__type\":".to_owned()),
        (400, format!(r#"{{"__type":"{CONDITION_FAILED}"}}x"#)),
        (500, format!(r#"{{"__type":"{CONDITION_FAILED}"}}"#)),
        (500, String::new()),
    ];
    let good = image("ver", &json!({ "N": "4" }));
    let malformed = [
        without("wid"),
        image("wid", &json!({ "B": "AQID" })),
        image("wid", &json!({ "B": STANDARD.encode([1; 17]) })),
        image("wid", &json!({ "B": "not base64!" })),
        image("wid", &json!({ "S": "AQIDBAUGBwgAAAAAAAAAAQ==" })),
        image("ver", &json!({ "N": "4", "S": "4" })),
        image("pk", &json!({ "S": "shard#7", "N": "7" })),
        image(
            "val",
            &json!({ "B": STANDARD.encode(vec![0; ITEM_LIMIT + 1]) }),
        ),
    ];
    let reads = reads.into_iter().chain(
        malformed
            .iter()
            .map(|image| json!({ "Item": image }))
            .chain([
                json!({ "Item": good, "Attributes": good }),
                json!({ "Item": good, "Table": {} }),
            ])
            .map(|body| (200, body.to_string())),
    );
    for (status, body) in reads {
        let replay = Replay::new(status, &body);
        assert_eq!(
            table_at(&replay, "fake", DEADLINE).get("shard#7"),
            Err(Fault::Transport),
            "{status} {body}"
        );
        assert_eq!(replay.sent(), 1, "{status} {body}: one request");
    }
    for (body, expected) in [
        ("{} \n".to_owned(), Ok(None)),
        (
            json!({ "Item": image("ver", &json!({ "N": "4" })), "ConsumedCapacity": {} })
                .to_string(),
            Ok(Some(Item {
                version: Version::new(4).unwrap(),
                value: b"record".to_vec(),
            })),
        ),
        (
            item("ver", json!({ "N": "4" })),
            Ok(Some(Item {
                version: Version::new(4).unwrap(),
                value: b"record".to_vec(),
            })),
        ),
        (
            json!({ "Item": image(
                "val",
                &json!({ "B": STANDARD.encode(vec![7; ITEM_LIMIT]) }),
            ) })
            .to_string(),
            Ok(Some(Item {
                version: Version::new(4).unwrap(),
                value: vec![7; ITEM_LIMIT],
            })),
        ),
    ] {
        let replay = Replay::new(200, &body);
        assert_eq!(
            table_at(&replay, "fake", DEADLINE).get("shard#7"),
            expected,
            "{body}"
        );
    }

    let old = |field: &str, value: Value| json!({ "Attributes": image(field, &value) }).to_string();
    let exact = Write::Exact {
        expect: Version::new(4).unwrap(),
        value: Vec::new(),
    };
    let writes = [
        (200, old("pk", json!({ "S": "shard#8" }))),
        (200, old("ver", json!({ "N": "0" }))),
        (200, old("ver", json!({ "N": "18446744073709551615" }))),
        (200, old("ver", json!({ "N": "-1" }))),
        (200, old("ver", json!({ "N": "4.0" }))),
        (200, old("val", json!({ "B": "not base64!" }))),
        (200, json!({ "Attributes": without("val") }).to_string()),
        (
            200,
            json!({ "__type": null, "Attributes": image("ver", &json!({ "N": "4" })) }).to_string(),
        ),
        (400, r#"{"__type":7}"#.to_owned()),
        (200, "{\"Attributes\":{}}".to_owned()),
        (200, "{".to_owned()),
        (200, "{}x".to_owned()),
        (200, String::new()),
        (200, "x{}".to_owned()),
        (200, r#"{"Attributes":null}"#.to_owned()),
        (200, format!("x{}", old("ver", json!({ "N": "4" })))),
        (200, old("ver", json!({ "N": "+4" }))),
        (200, old("ver", json!({ "N": "18446744073709551616" }))),
        (200, old("pk", json!({ "S": "shard#70" }))),
        (201, old("ver", json!({ "N": "4" }))),
        (299, "{}".to_owned()),
        (399, format!(r#"{{"__type":"{CONDITION_FAILED}"}}"#)),
        (
            400,
            r#"{"message":"The conditional request failed"}"#.to_owned(),
        ),
        (200, r#"{"__type":""}"#.to_owned()),
        (200, r#"{"__type":null}"#.to_owned()),
        (
            200,
            json!({ "__type": "", "Attributes": image("ver", &json!({ "N": "4" })) }).to_string(),
        ),
        (400, format!(r#"x{{"__type":"{CONDITION_FAILED}"}}"#)),
        (200, r#"{"ConsumedCapacity":{}}"#.to_owned()),
        (
            200,
            json!({ "Item": image("ver", &json!({ "N": "4" })) }).to_string(),
        ),
        (400, format!(r#"{{"__type":"{CONDITION_FAILED}"}}x"#)),
        (
            400,
            json!({ "__type": format!("{CONDITION_FAILED}\n") }).to_string(),
        ),
        (400, json!({ "__type": "x".repeat(257) }).to_string()),
        (500, format!(r#"{{"__type":"{CONDITION_FAILED}"}}"#)),
    ];
    let writes = writes.into_iter().chain(
        malformed
            .iter()
            .map(|image| json!({ "Attributes": image }))
            .chain([
                json!({ "Attributes": good, "Item": good }),
                json!({ "Attributes": good, "Table": {} }),
            ])
            .map(|body| (200, body.to_string())),
    );
    for (status, body) in writes {
        let replay = Replay::new(status, &body);
        assert_eq!(
            table_at(&replay, "fake", DEADLINE).write("shard#7", &exact),
            Err(Fault::Transport),
            "{status} {body}"
        );
        assert_eq!(replay.sent(), 1, "{status} {body}: one request");
    }
    for (status, body, expected) in [
        (200, old("ver", json!({ "N": "4" })), Ok(5)),
        (200, old("ver", json!({ "N": "9" })), Ok(10)),
        (200, old("ver", json!({ "N": "5" })), Ok(6)),
        (200, old("ver", json!({ "N": "3" })), Ok(4)),
        (200, old("ver", json!({ "N": "1" })), Ok(2)),
        (
            200,
            old("ver", json!({ "N": (u64::MAX - 1).to_string() })),
            Ok(u64::MAX),
        ),
        (200, "{} ".to_owned(), Ok(1)),
        (
            200,
            json!({ "Attributes": image("ver", &json!({ "N": "4" })), "ConsumedCapacity": {} })
                .to_string(),
            Ok(5),
        ),
        (
            400,
            format!(r#"{{"__type":"{CONDITION_FAILED}"}} "#),
            Err(Fault::Error(CONDITION_FAILED.into())),
        ),
        (
            499,
            format!(r#"{{"__type":"{CONDITION_FAILED}"}}"#),
            Err(Fault::Error(CONDITION_FAILED.into())),
        ),
    ] {
        let replay = Replay::new(status, &body);
        assert_eq!(
            table_at(&replay, "fake", DEADLINE).write("shard#7", &exact),
            expected.map(|ver| Version::new(ver).unwrap()),
            "{status} {body}"
        );
    }

    let replay = Replay::new(200, "{}");
    let last = Write::Exact {
        expect: Version::new(u64::MAX).unwrap(),
        value: Vec::new(),
    };
    assert_eq!(
        Dynamo(table_at(&replay, "fake", DEADLINE)).write(&Key::Shard(shard()), &last),
        Outcome::NotCommitted(Refusal::Rejected)
    );
    assert_eq!(replay.sent(), 0, "nothing sent");
}

#[test]
fn an_error_code_passes_whole_at_4xx_and_is_a_transport_fault_at_every_other_status() {
    let service = |name: &str| format!("com.amazonaws.dynamodb.v20120810#{name}");
    let codes = [
        service("ResourceNotFoundException"),
        "ResourceNotFoundException".to_owned(),
        CONDITION_FAILED.to_owned(),
        "com.amazon.coral.validate#ValidationException".to_owned(),
        "com.amazon.coral.service#AccessDeniedException".to_owned(),
        "com.amazon.coral.service#UnrecognizedClientException".to_owned(),
        "com.amazon.coral.service#ExpiredTokenException".to_owned(),
        service("ThrottlingException"),
        service("ProvisionedThroughputExceededException"),
        service("RequestLimitExceeded"),
        service("ItemCollectionSizeLimitExceededException"),
        service("TransactionConflictException"),
        service("InternalServerError"),
        "x".repeat(256),
        String::new(),
    ];
    let writes = [
        Write::Create(Vec::new()),
        Write::Exact {
            expect: Version::new(4).unwrap(),
            value: Vec::new(),
        },
    ];
    for code in &codes {
        let body = json!({ "__type": code, "message": "refused" }).to_string();
        for status in [
            200, 201, 299, 300, 307, 399, 400, 403, 404, 413, 429, 499, 500, 503, 599,
        ] {
            let expected = if (400..=499).contains(&status) {
                Err(Fault::Error(code.clone()))
            } else {
                Err(Fault::Transport)
            };
            let replay = Replay::new(status, &body);
            let mut table = table_at(&replay, "fake", DEADLINE);
            assert_eq!(
                table.get("shard#7").map(drop),
                expected,
                "get {status} {code}"
            );
            for write in &writes {
                assert_eq!(
                    table.write("shard#7", write).map(drop),
                    expected,
                    "{write:?} {status} {code}"
                );
            }
            assert_eq!(replay.sent(), 3, "{status} {code}: one request per call");
        }
    }
}

#[test]
fn the_fake_table_takes_planted_replies_in_arrival_order() {
    let fake = FakeTable::new();
    for status in [500, 503] {
        fake.plant(Plant::Reply {
            apply: false,
            status,
            body: "{}".into(),
        });
    }
    let get = json!({ "Key": { "pk": { "S": "shard#7" } }, "ConsistentRead": true }).to_string();
    let statuses = [(); 3].map(|()| send(&fake, "GetItem", &get).0);
    assert_eq!(statuses, [500, 503, 200]);
}

fn coded_server_fault() -> Scripted {
    let body = br#"{"__type":"com.amazonaws.dynamodb.v20120810#InternalServerError"}"#;
    let server = serve(move |_| Answer::Reply(reply("500 Internal Server Error", body)));
    Scripted {
        name: "coded HTTP 500",
        host: server.host(),
        served: Some(server.served),
        tls: false,
        requests: 1,
        expect: Expect::Reply(500, body),
        step: None,
    }
}

#[test]
fn every_scripted_fault_sends_at_most_one_request_and_maps_to_its_fault() {
    let deadline = Duration::from_millis(500);
    for write in [false, true] {
        let scripted: Vec<Scripted> = faults(deadline)
            .into_iter()
            .chain([coded_server_fault()])
            .collect();
        for fault in &scripted {
            let wire = Counting::new(if fault.tls {
                Https::new()
            } else {
                Https::plain()
            });
            let sends = Rc::clone(&wire.sends);
            let mut table = table_at(wire, &fault.host, deadline);
            let start = Instant::now();
            let outcome = if write {
                table.write("shard#7", &Write::Create(Vec::new())).map(drop)
            } else {
                table.get("shard#7").map(drop)
            };
            assert!(
                start.elapsed() < deadline + Duration::from_millis(250),
                "{}",
                fault.name
            );
            let expected = match &fault.expect {
                Expect::Reply(status, body) => {
                    match (*status, serde_json::from_slice::<Value>(body).ok()) {
                        (200, Some(Value::Object(object))) if !object.contains_key("__type") => {
                            Ok(())
                        }
                        (400..=499, Some(object)) if object["__type"].is_string() => {
                            Err(Fault::Error(object["__type"].as_str().unwrap().into()))
                        }
                        _ => Err(Fault::Transport),
                    }
                }
                Expect::Lost(Stage::Credentials | Stage::Connect, _) => Err(Fault::Unsent),
                Expect::Lost(Stage::Exchange, _) => Err(Fault::Transport),
            };
            assert_eq!(outcome, expected, "{} write={write}", fault.name);
            assert_eq!(sends.get(), 1, "{}: one send", fault.name);
        }
        assert_eq!(settled(&scripted), Ok(()), "write={write}");
    }
}

fn late_lookup(_: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    thread::sleep(Duration::from_millis(600));
    Err(std::io::ErrorKind::NotFound.into())
}

/// The 600 ms sleep makes the 300 ms call deadline expire during the
/// lookup, before `late_lookup` returns `NotFound`.
#[test]
fn a_call_lost_at_each_step_ahead_of_the_request_reads_unsent_and_the_first_fault_names_the_step() {
    let deadline = Duration::from_millis(300);
    let plain_reply = greet(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    let reset = serve(|_| Answer::Reset(Vec::new()));
    type Case = (fn() -> Https, String, &'static str, Fault);
    let cases: [Case; 4] = [
        (
            || Https::resolving(late_lookup),
            "store.invalid:443".to_owned(),
            "stage: Connect, step: lookup, kind: TimedOut",
            Fault::Unsent,
        ),
        (
            Https::plain,
            refused().to_string(),
            "stage: Connect, step: connect, kind: ConnectionRefused",
            Fault::Unsent,
        ),
        (
            Https::new,
            plain_reply.host(),
            "stage: Connect, step: handshake, kind: InvalidData",
            Fault::Unsent,
        ),
        (
            Https::plain,
            reset.host(),
            "stage: Exchange, kind: ConnectionReset",
            Fault::Transport,
        ),
    ];
    for (wire, host, named, class) in cases {
        let mut table = table_at(wire(), &host, deadline);
        let faults = table.faults();
        assert_eq!(table.get("shard#7"), Err(class.clone()), "{named}");
        let create = Write::Create(Vec::new());
        let written = table.write("shard#7", &create);
        assert_eq!(written, Err(class.clone()), "{named}");
        let head = format!("Fault {{ action: \"GetItem\", {named}, elapsed: ");
        let text = format!("{:?}", faults.take().unwrap().first);
        assert!(text.starts_with(&head), "{text}");
        assert_eq!(faults.take(), None, "{named}");
        let keys = ["shard#7".to_owned(), "shard#8".to_owned()];
        let lost = [Err(class.clone()), Err(class.clone())];
        assert_eq!(table.get_all(&keys), lost, "{named}: a call of two reads");
        let writes = keys.map(|key| (key, &create));
        let lost = [Err(class.clone()), Err(class)];
        assert_eq!(
            table.write_all(&writes),
            lost,
            "{named}: a call of two writes"
        );
        let text = format!("{:?}", faults.take().unwrap().first);
        assert!(
            text.starts_with(&head),
            "the first request of the two calls: {text}"
        );
        assert_eq!(faults.take(), None, "{named}");
    }
}

#[test]
fn a_coded_reply_and_an_answered_read_count_no_call_fault() {
    let fake = FakeTable::new();
    let mut table = opened(&fake);
    let faults = table.faults();
    fake.plant(Plant::Reply {
        apply: false,
        status: 500,
        body: r#"{"__type":"com.amazonaws.dynamodb.v20120810#InternalServerError"}"#.into(),
    });
    assert_eq!(table.get("shard#7"), Err(Fault::Transport));
    assert_eq!(table.get("shard#7"), Ok(None));
    assert_eq!(faults.take(), None::<CallFaults>);
}

/// A `Stage::Connect` fault ends the call before the service receives `PutItem`.
/// A `Stage::Exchange` fault stays `Unknown` (UNKNOWN-MAY-COMMIT).
#[test]
fn a_put_item_that_ends_at_connect_reads_not_sent_and_one_lost_in_the_exchange_reads_unknown() {
    let deadline = Duration::from_millis(500);
    let lost: Vec<Scripted> = faults(deadline)
        .into_iter()
        .filter(|fault| matches!(fault.expect, Expect::Lost(..)))
        .collect();
    let page = RecordClass::Page;
    let mut stages = Vec::new();
    for fault in &lost {
        let Expect::Lost(stage, _) = fault.expect else {
            unreachable!("the filter keeps the lost sends")
        };
        let wire = if fault.tls {
            Https::new()
        } else {
            Https::plain()
        };
        let table = table_at(wire, &fault.host, deadline);
        let mut client = StoreClient::open(Dynamo(table), Log::default()).unwrap();
        let (error, refused, unknown) = match stage {
            Stage::Connect => (StoreError::Refused(Refusal::Unsent), 1, 0),
            Stage::Exchange => (StoreError::Unknown, 0, 1),
            Stage::Credentials => unreachable!("{}: the role holds credentials", fault.name),
        };
        let created = client.create_shard(ShardRecord {
            namespace: Namespace::new([0x5a; 16]).unwrap(),
            ..record()
        });
        assert_eq!(created.map(drop), Err(error), "{}", fault.name);
        let tally = client.outcomes();
        let counts = (
            tally.get(page, Tallied::Refused),
            tally.get(page, Tallied::Unknown),
        );
        assert_eq!(counts, (refused, unknown), "{}", fault.name);
        stages.push(stage);
    }
    assert!(stages.contains(&Stage::Connect) && stages.contains(&Stage::Exchange));
    assert_eq!(
        settled(&lost),
        Ok(()),
        "each row's connections and complete request heads"
    );
}

/// When refresh fails and the client lacks valid cached credentials, `PutItem` ends at `Stage::Credentials`,
/// before `Wire::send`.
#[test]
fn a_put_item_whose_credential_refresh_fails_reads_not_sent_with_no_send() {
    let metadata = metadata(Arc::new(Mutex::new(Credentials::Fail)));
    let unwarmed = || {
        let wire = Counting::new(FakeTable::new());
        let sends = Rc::clone(&wire.sends);
        let client = crate::loopback::client(
            wire,
            "fake".to_owned(),
            metadata.address,
            Manual::at(origin()),
            DEADLINE,
        );
        let table = Table {
            client,
            name: NAME.to_owned(),
            namespace: Namespace::new([0x5a; 16]).unwrap(),
            nonce: NONCE,
            writes: 0,
            faults: Faults::default(),
            opened: Instant::now(),
            asked: None,
            calls: super::Calls::NONE,
        };
        (table, sends)
    };
    let create = Write::Create(Vec::new());
    let (mut table, sends) = unwarmed();
    let fault = table.client.send(&crate::loopback::call()).unwrap_err();
    assert_eq!(fault.stage, Stage::Credentials);
    assert_eq!(table.write("shard#7", &create), Err(Fault::Unsent));
    assert_eq!(table.get("shard#7"), Err(Fault::Unsent));
    assert_eq!(sends.get(), 0, "the wire sent nothing");
    let (table, sends) = unwarmed();
    let mut store = Dynamo(table);
    let key = Key::Shard(shard());
    assert_eq!(
        store.write(&key, &create),
        Outcome::NotCommitted(Refusal::Unsent)
    );
    assert_eq!(store.read(&key), Err(Unavailable));
    assert_eq!(sends.get(), 0, "the wire sent nothing");
}

#[test]
fn a_wire_that_resends_a_write_fails_the_one_attempt_check() {
    let deadline = Duration::from_millis(500);
    let reset = faults(deadline)
        .into_iter()
        .find(|fault| fault.name == "reset after the request")
        .unwrap();
    let mut table = table_at(Resend(Https::plain()), &reset.host, deadline);
    assert_eq!(
        table.write("shard#7", &Write::Create(Vec::new())),
        Err(Fault::Transport)
    );
    assert_eq!(
        reset.one_attempt(),
        Err("reset after the request: 2 requests, expected 1".to_owned())
    );
}

#[test]
fn a_silent_table_ends_the_write_at_its_deadline_with_one_request() {
    let silence = Duration::from_secs(2);
    let server = serve(move |_| silent(silence));
    let deadline = Duration::from_millis(200);
    let mut table = table_at(Https::plain(), &server.host(), deadline);
    let counts = || (server.served.connections(), server.served.requests());
    assert_eq!(counts(), (0, 0), "building the table reaches no service");
    let start = Instant::now();
    assert_eq!(
        table.write("shard#7", &Write::Create(Vec::new())),
        Err(Fault::Transport)
    );
    let elapsed = start.elapsed();
    assert!(elapsed >= deadline, "{elapsed:?}");
    assert!(elapsed < silence / 2, "{elapsed:?}");
    server.served.await_requests(1);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(counts(), (1, 1));
}

#[test]
fn a_throttling_reply_to_a_read_returns_as_soon_as_it_is_parsed() {
    let body = br#"{"__type":"com.amazonaws.dynamodb.v20120810#ThrottlingException"}"#;
    // After the reply, the server keeps the connection open past the call's
    // deadline. A reader that stops at `Content-Length` can finish before the
    // deadline; a reader waiting for EOF reaches the deadline.
    let server =
        serve(move |_| Answer::Stall(reply("400 Bad Request", body), Duration::from_secs(2)));
    let mut table = table_at(Https::plain(), &server.host(), DEADLINE);
    let throttled = Err(Fault::Error(
        "com.amazonaws.dynamodb.v20120810#ThrottlingException".into(),
    ));
    for call in 1..=2 {
        let start = Instant::now();
        assert_eq!(table.get("shard#7"), throttled, "call {call}");
        let elapsed = start.elapsed();
        assert!(elapsed < DEADLINE / 2, "call {call}: {elapsed:?}");
    }
    thread::sleep(Duration::from_millis(100));
    assert_eq!(server.served.requests(), 2, "one request per call");
}

#[test]
fn a_table_over_the_production_transport_is_send() {
    fn send<T: Send>() {}
    send::<Table<Https>>();
}

/// An exchange that passes every call to `inner` and compares the bytes of each volume item a read returns with the
/// bytes of the read before: `same` counts the reads that returned equal bytes, `other` the first read and each
/// read that returned other bytes, and `last` holds the bytes of the last read.
struct Compared<X> {
    inner: X,
    seen: Rc<RefCell<VolumeReads>>,
}

#[derive(Default)]
struct VolumeReads {
    same: u32,
    other: u32,
    last: Vec<u8>,
}

impl<X: Exchange> Exchange for Compared<X> {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let item = self.inner.get(key)?;
        if let (true, Some(item)) = (key.starts_with("volume#"), &item) {
            let mut seen = self.seen.borrow_mut();
            let same = seen.same + seen.other > 0 && seen.last == item.value;
            seen.same += u32::from(same);
            seen.other += u32::from(!same);
            seen.last.clone_from(&item.value);
        }
        Ok(item)
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// VOLUME-MEMO over the production table: a volume record that names its shard, stored through the production
/// `Table` and read through `Client::read_volume`, reads the stored record at the stored version at every read,
/// equal to a decode of the bytes the table returned for that read. The table returns equal bytes for each read
/// that no write preceded and for the read behind a second client's rewrite of the equal record, whose encoder
/// writes the one encoding again, and other bytes for the first read and the read behind an enrollment: 4 reads
/// of equal bytes and 2 of other bytes.
#[test]
fn a_volume_record_read_through_the_table_reads_equal_bytes_until_a_write_changes_its_value() {
    let fake = seeded();
    let key = Key::Volume(record().active);
    let owner = record().owner;
    let mut unenrolled = VolumeRecord {
        volume: record().active,
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: Layout {
            units: 64,
            slots: 3,
            slot_units: 3,
            entries: 64,
        },
        next: 0,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: Vec::new(),
        shard: Some(shard()),
    };
    let attach = unenrolled.push(EventKind::Attach, owner, ERA).unwrap();
    let mut enrolled = unenrolled.clone();
    enrolled.pairs.push(RecordedPair {
        host: owner,
        pair: Pair {
            exhid: Exhid::new([9; 16]).unwrap(),
            key: attachment_key(attach).unwrap(),
        },
        attach,
        limits: None,
    });
    let mut writer = over(&fake);
    let mut written = writer.create(key, unenrolled.clone()).unwrap();
    let seen = Rc::new(RefCell::new(VolumeReads::default()));
    let compared = Compared {
        inner: opened(&fake),
        seen: Rc::clone(&seen),
    };
    let mut reader = StoreClient::open(Dynamo(compared), Log::default()).unwrap();
    let mut reads = |count: usize, stored: &VolumeRecord, version: Version| {
        for _ in 0..count {
            let read = reader.read_volume(record().active).unwrap();
            assert_eq!((read.value(), read.version()), (stored, version));
            assert_eq!(
                VolumeRecord::decode(&seen.borrow().last).as_ref(),
                Ok(stored)
            );
        }
        (seen.borrow().same, seen.borrow().other)
    };
    assert_eq!(reads(3, &unenrolled, written.version()), (2, 1));
    written = writer.replace(&written, enrolled.clone()).unwrap();
    assert_eq!(reads(2, &enrolled, written.version()), (3, 2));
    let earlier = written;
    written = writer.replace(&earlier, enrolled.clone()).unwrap();
    assert_eq!(
        reads(1, &enrolled, written.version()),
        (4, 2),
        "a rewrite of the equal record stores equal bytes at a later version"
    );
    assert_eq!(written.version().get(), 3);
    assert_eq!(
        writer.replace(&earlier, enrolled.clone()),
        Err(StoreError::Refused(Refusal::Condition)),
        "a write that names the version ahead of the rewrite"
    );
    written = writer.replace(&written, enrolled.clone()).unwrap();
    assert_eq!(written.version().get(), 4);
    let last = writer.read_volume(record().active).unwrap();
    assert_eq!(
        (last.value(), last.version()),
        (&enrolled, written.version())
    );
}

#[test]
fn a_create_behind_a_read_with_a_second_reply_reads_its_own_refusal() {
    let count = Mutex::new(0);
    let server = serve(move |_| {
        let mut count = count.lock().unwrap();
        *count += 1;
        match *count {
            1 => {
                let absent = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
                Answer::Keep([absent.as_slice(), absent.as_slice()].concat())
            }
            _ => {
                let body = format!("{{\"__type\":\"{CONDITION_FAILED}\"}}");
                let head = format!(
                    "HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                );
                Answer::Keep([head.into_bytes(), body.into_bytes()].concat())
            }
        }
    });
    let mut store = Dynamo(table_at(Https::plain(), &server.host(), DEADLINE));
    let key = Key::Shard(Shard::new(7).unwrap());
    assert_eq!(store.read(&key), Ok(None));
    assert_eq!(
        store.write(&key, &Write::Create(vec![1])),
        Outcome::NotCommitted(Refusal::Condition)
    );
    assert_eq!(
        (server.served.connections(), server.served.requests()),
        (2, 2)
    );
}

/// A batch of two page writes sends two `PutItem` requests, each with its own write ID, and returns each
/// request's outcome at its own position: the table applies both writes and the sender loses the first reply, so
/// page 0 reads unknown and page 1 reads its committed version. A `write_all` that pairs replies with the writes
/// that returned one gives page 0 the reply of page 1, and one that takes one write ID a call repeats it.
#[test]
fn a_batch_pairs_each_outcome_with_its_own_write() {
    let fake = seeded();
    let mut owner = over(&fake);
    let pages = [0, 1].map(|at| Key::Page(shard(), at));
    let reads = pages.map(|page| owner.read::<CoveragePage>(page).unwrap());
    let next = |read: &kestrike::storage::store::Read<CoveragePage>| CoveragePage {
        fence: 9,
        ..read.value().clone()
    };
    let (sent, committed) = (fake.requests().len(), fake.commits().len());
    fake.plant(Plant::Lose { apply: true });
    let results: Vec<Result<Version, StoreError>> = owner
        .replace_all(reads.iter().map(|read| (read, next(read))))
        .into_iter()
        .map(|result| result.map(|read| read.version()))
        .collect();
    assert_eq!(
        results,
        [
            Err(StoreError::Unknown),
            reads[1].version().next().ok_or(StoreError::Unknown)
        ]
    );
    assert_eq!(
        fake.requests().len(),
        sent + 2,
        "one request for each write"
    );
    let commits = fake.commits().split_off(committed);
    let keys: Vec<&str> = commits.iter().map(|commit| commit.key.as_str()).collect();
    assert_eq!(keys, ["page#7#0", "page#7#1"]);
    assert_ne!(commits[0].wid, commits[1].wid);
}

const CHARGED: &str = r#"{"ConsumedCapacity":{"TableName":"kestrike-store","CapacityUnits":1.0}}"#;

#[test]
fn a_write_asks_for_the_old_item_and_a_write_of_a_call_for_its_capacity() {
    let fake = FakeTable::new();
    fake.seed("page#7#1", 4, b"old", [9; 16]);
    let mut table = opened(&fake);
    let first = Write::Create(b"new".to_vec());
    let replace = |expect: u64| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: b"new".to_vec(),
    };
    assert_eq!(table.write("page#7#0", &first), Ok(Version::FIRST));
    assert_eq!(
        table.write("page#7#1", &replace(4)),
        Ok(Version::new(5).unwrap())
    );
    let second = replace(5);
    let both = [
        ("page#7#2".to_owned(), &first),
        ("page#7#1".to_owned(), &second),
    ];
    assert_eq!(
        table.write_all(&both),
        [Ok(Version::FIRST), Ok(Version::new(6).unwrap())]
    );
    let requests = fake.requests();
    let sent: Vec<Vec<(&str, &str)>> = requests
        .iter()
        .filter(|(action, _)| action == "PutItem")
        .map(|(_, body)| {
            let members = body.as_object().unwrap().iter();
            members
                .map(|(name, value)| (name.as_str(), value.as_str().unwrap_or("")))
                .collect()
        })
        .collect();
    let create = |name, value| {
        vec![
            ("ConditionExpression", "attribute_not_exists(pk)"),
            ("Item", ""),
            (name, value),
            ("TableName", NAME),
        ]
    };
    let exact = |name, value| {
        vec![
            ("ConditionExpression", "ver = :expect"),
            ("ExpressionAttributeValues", ""),
            ("Item", ""),
            (name, value),
            ("TableName", NAME),
        ]
    };
    assert_eq!(
        sent,
        [
            create("ReturnValues", "ALL_OLD"),
            exact("ReturnValues", "ALL_OLD"),
            create("ReturnConsumedCapacity", "TOTAL"),
            exact("ReturnConsumedCapacity", "TOTAL"),
        ]
    );
}

struct Sized(FakeTable, Arc<Mutex<Vec<usize>>>);

impl Wire for Sized {
    fn send(&self, request: &Request<'_>, deadline: Instant) -> Result<Reply, Lost> {
        let reply = self.0.send(request, deadline)?;
        self.1.lock().unwrap().push(reply.body.len());
        Ok(reply)
    }
}

#[test]
fn a_write_of_a_call_receives_no_value_it_replaces_and_a_single_write_the_item() {
    let fake = FakeTable::new();
    let keys = ["page#7#0", "page#7#1"];
    for key in keys {
        fake.seed(key, 1, &[7; 102_400], [9; 16]);
    }
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let wire = Sized(fake.clone(), Arc::clone(&sizes));
    let mut table = Table::open(store_client(wire, "fake", DEADLINE), NAME).unwrap();
    sizes.lock().unwrap().clear();
    let replace = |expect: u64| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: vec![8; 102_400],
    };
    let (first, second, third) = (replace(1), replace(2), replace(3));
    assert_eq!(
        table.write_all(&[(keys[0].to_owned(), &first)]),
        [Ok(Version::new(2).unwrap())]
    );
    let both = [(keys[0].to_owned(), &second), (keys[1].to_owned(), &first)];
    assert_eq!(
        table.write_all(&both),
        [Ok(Version::new(3).unwrap()), Ok(Version::new(2).unwrap())]
    );
    assert_eq!(table.write(keys[0], &third), Ok(Version::new(4).unwrap()));
    let sizes = sizes.lock().unwrap();
    assert_eq!(sizes.len(), 4, "one reply for each write");
    assert!(
        sizes[..3].iter().all(|size| *size <= 1024),
        "reply bodies of {sizes:?} bytes to the writes of a call"
    );
    assert!(
        sizes[3] > 102_400,
        "a reply body of {} bytes to the single write",
        sizes[3]
    );
}

#[test]
fn a_write_of_a_call_commits_at_the_version_its_request_stores() {
    let replay = Replay::new(200, CHARGED);
    let create = Write::Create(Vec::new());
    let exact = [4, 1, 41, u64::MAX - 1].map(|expect| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: Vec::new(),
    });
    let next = [5, 2, 42, u64::MAX, 1].map(|version| Ok(Version::new(version).unwrap()));
    let named: Vec<(String, &Write)> = exact
        .iter()
        .chain([&create])
        .enumerate()
        .map(|(at, write)| (format!("page#7#{at}"), write))
        .collect();
    for (write, next) in named.iter().zip(&next) {
        assert_eq!(
            table_at(&replay, "fake", DEADLINE).write_all(std::slice::from_ref(write)),
            std::slice::from_ref(next),
            "{write:?}"
        );
    }
    assert_eq!(table_at(&replay, "fake", DEADLINE).write_all(&named), next);
    assert_eq!(replay.sent(), 10, "one request for each write");
}

#[test]
fn only_the_capacity_of_its_table_commits_a_write_of_a_call() {
    let old = json!({ "Attributes": image("ver", &json!({ "N": "4" })) }).to_string();
    let charged: Value = serde_json::from_str(CHARGED).unwrap();
    let capacity = |used: Value| json!({ "ConsumedCapacity": used }).to_string();
    let mut beside = charged.clone();
    beside["Attributes"] = image("ver", &json!({ "N": "4" }));
    let mut typed = charged.clone();
    typed["__type"] = Value::Null;
    let exact = Write::Exact {
        expect: Version::new(4).unwrap(),
        value: Vec::new(),
    };
    let create = Write::Create(Vec::new());
    let refused = [
        (200, "{}".to_owned()),
        (200, "{} ".to_owned()),
        (200, String::new()),
        (200, old),
        (
            200,
            json!({ "Item": image("ver", &json!({ "N": "4" })) }).to_string(),
        ),
        (200, capacity(json!({}))),
        (200, capacity(Value::Null)),
        (200, capacity(json!(NAME))),
        (200, capacity(json!([NAME]))),
        (200, capacity(json!({ "CapacityUnits": 1.0 }))),
        (
            200,
            capacity(json!({ "TableName": null, "CapacityUnits": 1.0 })),
        ),
        (
            200,
            capacity(json!({ "TableName": [NAME], "CapacityUnits": 1.0 })),
        ),
        (
            200,
            capacity(json!({ "TableName": "kestrike-stor", "CapacityUnits": 1.0 })),
        ),
        (
            200,
            capacity(json!({ "TableName": "kestrike-store2", "CapacityUnits": 1.0 })),
        ),
        (200, beside.to_string()),
        (200, typed.to_string()),
        (200, format!("{CHARGED}x")),
        (200, format!("x{CHARGED}")),
        (200, CHARGED[..CHARGED.len() - 1].to_owned()),
        (201, CHARGED.to_owned()),
        (204, CHARGED.to_owned()),
        (307, CHARGED.to_owned()),
        (500, CHARGED.to_owned()),
        (500, format!(r#"{{"__type":"{CONDITION_FAILED}"}}"#)),
    ];
    for (status, body) in refused {
        for write in [&exact, &create] {
            let replay = Replay::new(status, &body);
            assert_eq!(
                table_at(&replay, "fake", DEADLINE).write_all(&[("shard#7".to_owned(), write)]),
                [Err(Fault::Transport)],
                "{status} {body} {write:?}"
            );
            assert_eq!(replay.sent(), 1, "{status} {body}: one request");
        }
    }
    let larger = capacity(json!({ "TableName": NAME, "CapacityUnits": 41.0 }));
    for (status, body, expected) in [
        (200, CHARGED.to_owned(), Ok(5)),
        (200, format!("{CHARGED} \n"), Ok(5)),
        (200, larger, Ok(5)),
        (
            400,
            format!(r#"{{"__type":"{CONDITION_FAILED}"}}"#),
            Err(Fault::Error(CONDITION_FAILED.into())),
        ),
    ] {
        let replay = Replay::new(status, &body);
        assert_eq!(
            table_at(&replay, "fake", DEADLINE).write_all(&[("shard#7".to_owned(), &exact)]),
            [expected.map(|ver| Version::new(ver).unwrap())],
            "{status} {body}"
        );
    }
}

#[test]
fn a_page_write_answered_with_the_empty_object_reads_unknown_and_adopts_nothing() {
    let fake = seeded();
    let log = Log::default();
    let mut owner = logged(&fake, &log);
    let page = Key::Page(shard(), 1);
    let read = owner.read::<CoveragePage>(page).unwrap();
    let before = (log.load().unwrap(), fake.item("page#7#1"));
    fake.plant(Plant::Reply {
        apply: false,
        status: 200,
        body: "{}".into(),
    });
    let next = CoveragePage {
        fence: 9,
        ..read.value().clone()
    };
    let written = owner.replace_all([(&read, next)]).pop().unwrap();
    assert_eq!(written.map(drop), Err(StoreError::Unknown));
    assert_eq!(
        (log.load().unwrap(), fake.item("page#7#1")),
        before,
        "nothing adopted and nothing stored"
    );
    let again = owner.read::<CoveragePage>(page).unwrap();
    assert_eq!(
        (again.version(), again.value()),
        (read.version(), read.value()),
        "the client stays admitted and reads the page as it stood"
    );
}

#[test]
fn a_single_write_applied_against_its_condition_withdraws_its_writer_at_the_reply() {
    let key = Key::Shard(shard());
    let fake = seeded();
    let (mut owner, mut stale) = (over(&fake), over(&fake));
    let old = stale.read::<ShardRecord>(key).unwrap();
    let current = owner.read::<ShardRecord>(key).unwrap();
    owner.bump(&current).unwrap();
    assert_eq!(fake.item("shard#7").unwrap()["ver"], json!({ "N": "2" }));
    let commits = fake.commits().len();
    fake.plant(Plant::Unconditioned);
    assert_eq!(
        stale.replace(&old, *old.value()).map(drop),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    assert_eq!(
        fake.commits().len(),
        commits + 1,
        "the table applied the write over version 2 under a condition on version 1"
    );
    assert_eq!(
        stale.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Withdrawn)
    );
}

#[test]
fn a_page_write_applied_against_its_condition_commits_and_the_owner_s_read_regresses() {
    let fake = seeded();
    let page = Key::Page(shard(), 1);
    let (mut owner, mut stale) = (over(&fake), over(&fake));
    let old = stale.read::<CoveragePage>(page).unwrap();
    let fenced = |read: &kestrike::storage::store::Read<CoveragePage>, fence| CoveragePage {
        fence,
        ..read.value().clone()
    };
    let mut held = owner.read::<CoveragePage>(page).unwrap();
    for fence in [1, 2] {
        let next = fenced(&held, fence);
        held = owner.replace_all([(&held, next)]).pop().unwrap().unwrap();
    }
    assert_eq!(held.version(), Version::new(3).unwrap());
    fake.plant(Plant::Unconditioned);
    let next = fenced(&old, 9);
    let written = stale.replace_all([(&old, next)]).pop().unwrap().unwrap();
    assert_eq!(
        (old.version(), written.version()),
        (Version::FIRST, Version::new(2).unwrap()),
        "the stale writer reads a commit at its condition's successor"
    );
    assert_eq!(
        fake.item("page#7#1").unwrap()["ver"],
        json!({ "N": "2" }),
        "the table holds the stale write below the owner's version"
    );
    assert!(stale.read::<CoveragePage>(page).is_ok(), "still admitted");
    assert_eq!(
        owner.read::<CoveragePage>(page).map(drop),
        Err(StoreError::Regression(Regression::Value(page)))
    );
}

#[test]
fn a_write_refused_ahead_of_sending_takes_no_reply_of_the_writes_beside_it() {
    let fake = FakeTable::new();
    let mut table = opened(&fake);
    let sent = fake.requests().len();
    let create = Write::Create(b"new".to_vec());
    let over_limit = Write::Create(vec![0; ITEM_LIMIT]);
    let writes = [
        ("page#7#0".to_owned(), &create),
        ("page#7#1".to_owned(), &over_limit),
        ("page#7#2".to_owned(), &create),
    ];
    fake.plant(Plant::Reply {
        apply: true,
        status: 200,
        body: CHARGED.into(),
    });
    fake.plant(Plant::Reply {
        apply: false,
        status: 400,
        body: format!(r#"{{"__type":"{CONDITION_FAILED}"}}"#),
    });
    assert_eq!(
        table.write_all(&writes),
        [
            Ok(Version::FIRST),
            Err(Fault::Error("ValidationException".into())),
            Err(Fault::Error(CONDITION_FAILED.into())),
        ]
    );
    let keys: Vec<Value> = fake.requests()[sent..]
        .iter()
        .map(|(_, body)| body["Item"]["pk"]["S"].clone())
        .collect();
    assert_eq!(
        keys,
        ["page#7#0", "page#7#2"],
        "the refused write sends nothing"
    );
}

/// A wire that records the size of each `send_all` call it receives.
struct Groups(FakeTable, Arc<Mutex<Vec<usize>>>);

impl Wire for Groups {
    fn send(&self, request: &Request<'_>, deadline: Instant) -> Result<Reply, Lost> {
        self.0.send(request, deadline)
    }

    fn send_all(&self, requests: &[Request<'_>], deadline: Instant) -> Vec<Result<Reply, Lost>> {
        self.1.lock().unwrap().push(requests.len());
        self.0.send_all(requests, deadline)
    }
}

#[test]
fn a_batch_reaches_the_wire_in_groups_of_at_most_sixty_four() {
    let fake = FakeTable::new();
    let groups = Arc::new(Mutex::new(Vec::new()));
    let wire = Groups(fake.clone(), Arc::clone(&groups));
    let mut table = Table::open(store_client(wire, "fake", DEADLINE), NAME).unwrap();
    let creates: Vec<Write> = (0..70).map(|at| Write::Create(vec![at])).collect();
    let keys: Vec<String> = (0..70).map(|at| format!("page#7#{at}")).collect();
    let writes: Vec<(String, &Write)> = keys.iter().cloned().zip(&creates).collect();
    let written = table.write_all(&writes);
    assert_eq!(written, vec![Ok(Version::FIRST); 70]);
    assert_eq!(*groups.lock().unwrap(), [64, 6]);
    assert_eq!(fake.commits().len(), 70);
    let sent = fake.requests().len();
    let read = table.get_all(&keys);
    let stored: Vec<_> = (0..70)
        .map(|at| {
            Ok(Some(Item {
                version: Version::FIRST,
                value: vec![at],
            }))
        })
        .collect();
    assert_eq!(read, stored);
    assert_eq!(*groups.lock().unwrap(), [64, 6, 64, 6]);
    assert_eq!(fake.requests().len(), sent + 70, "one request for each key");
}

#[test]
fn the_store_client_of_a_table_reads_seventy_records_of_no_stated_size_in_groups_of_sixteen_and_its_class_states_64_requests_and_6553600_bytes_a_call()
 {
    let fake = FakeTable::new();
    let groups = Arc::new(Mutex::new(Vec::new()));
    let wire = Groups(fake.clone(), Arc::clone(&groups));
    let table = Table::open(store_client(wire, "fake", DEADLINE), NAME).unwrap();
    let class = Dynamo(table);
    assert_eq!((class.at_once(), class.call_bytes()), (64, 6_553_600));
    let mut client = StoreClient::open(class, Log::default()).unwrap();
    let created = client.create_shard(ShardRecord {
        pages: NonZeroU16::new(70).unwrap(),
        ..record()
    });
    assert!(created.is_ok(), "{:?}", created.err());
    groups.lock().unwrap().clear();
    let keys: Vec<Key> = (0..70).map(|page| Key::Page(shard(), page)).collect();
    let read = client.read_all::<CoveragePage>(&keys);
    assert!(read.iter().all(Result::is_ok), "{read:?}");
    assert_eq!(*groups.lock().unwrap(), [16, 16, 16, 16, 6]);
}

struct Unsending(FakeTable);

impl Wire for Unsending {
    fn send(&self, request: &Request<'_>, deadline: Instant) -> Result<Reply, Lost> {
        self.0.send(request, deadline)
    }

    fn send_all(&self, requests: &[Request<'_>], deadline: Instant) -> Vec<Result<Reply, Lost>> {
        let unsent = Lost {
            at: LostAt::Connect,
            step: None,
            kind: std::io::ErrorKind::WouldBlock,
        };
        let sent = requests.iter().enumerate().map(|(at, request)| match at {
            1 => Err(unsent),
            _ => self.0.send(request, deadline),
        });
        sent.collect()
    }
}

#[test]
fn a_write_of_a_call_that_was_not_sent_reads_unsent_beside_the_commits_of_the_others() {
    let fake = FakeTable::new();
    let mut table = Table::open(
        store_client(Unsending(fake.clone()), "fake", DEADLINE),
        NAME,
    )
    .unwrap();
    let create = Write::Create(vec![7]);
    let writes: Vec<(String, &Write)> =
        (0..3).map(|at| (format!("page#7#{at}"), &create)).collect();
    let written = table.write_all(&writes);
    assert_eq!(
        written,
        [Ok(Version::FIRST), Err(Fault::Unsent), Ok(Version::FIRST)]
    );
    let commits = fake.commits();
    let keys: Vec<&str> = commits.iter().map(|commit| commit.key.as_str()).collect();
    assert_eq!(keys, ["page#7#0", "page#7#2"]);
}

#[test]
fn the_store_client_of_a_table_reads_a_clock_that_a_pause_advances_by_its_wait() {
    let mut client = over(&FakeTable::new());
    let before = client.pause(0).expect("a table keeps a clock");
    let after = client.pause(2_000).expect("a table keeps a clock");
    assert!(after - before >= 2_000, "{before} us and then {after} us");
}

struct Limits(FakeTable, Arc<Mutex<Vec<Instant>>>);

impl Wire for Limits {
    fn send(&self, request: &Request<'_>, deadline: Instant) -> Result<Reply, Lost> {
        self.1.lock().unwrap().push(deadline);
        self.0.send(request, deadline)
    }
}

fn limited(deadline: Duration) -> (FakeTable, Arc<Mutex<Vec<Instant>>>, Table<Limits, Manual>) {
    let fake = FakeTable::new();
    fake.seed("shard#7", 4, b"old", [9; 16]);
    let limits = Arc::new(Mutex::new(Vec::new()));
    let wire = Limits(fake.clone(), Arc::clone(&limits));
    let table = Table::open(store_client(wire, "fake", deadline), NAME).unwrap();
    limits.lock().unwrap().clear();
    (fake, limits, table)
}

fn step() -> Write {
    Write::Exact {
        expect: Version::new(4).unwrap(),
        value: b"new".to_vec(),
    }
}

fn puts(fake: &FakeTable) -> Vec<Value> {
    let requests = fake.requests();
    let puts = requests
        .into_iter()
        .filter(|(action, _)| action == "PutItem");
    puts.map(|(_, body)| body).collect()
}

#[test]
fn a_short_ask_ends_at_250_ms_and_its_second_ask_takes_the_rest_of_the_second_for_the_same_write() {
    use kestrike::storage::store::{Ask, Pace};
    let (fake, limits, mut table) = limited(DEADLINE);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    fake.plant(Plant::Lose { apply: false });
    let before = Instant::now();
    let first = table.write_asked(&asked, Ask::Short);
    let after = Instant::now();
    assert_eq!(first, (vec![Err(Fault::Transport)], Pace::Silent));
    let second = table.write_asked(&asked, Ask::Rest);
    assert_eq!(second.0, [Ok(Version::new(5).unwrap())]);
    let limits = limits.lock().unwrap().clone();
    let slack = Duration::from_millis(1);
    assert!(
        before + crate::ASK <= limits[0] && limits[0] <= after + crate::ASK,
        "the short ask's deadline lies {:?} behind its start",
        limits[0] - before
    );
    assert!(
        before + DEADLINE <= limits[1] && limits[1] <= after + DEADLINE + slack,
        "the second ask's deadline lies {:?} behind the first ask's start",
        limits[1] - before
    );
    let sent = puts(&fake);
    assert_eq!(sent.len(), 2);
    for member in [
        "TableName",
        "ConditionExpression",
        "ExpressionAttributeValues",
    ] {
        assert_eq!(sent[0][member], sent[1][member], "{member}");
    }
    for attribute in ["pk", "ver", "val"] {
        assert_eq!(
            sent[0]["Item"][attribute], sent[1]["Item"][attribute],
            "{attribute}"
        );
    }
    assert_ne!(sent[0]["Item"]["wid"], sent[1]["Item"]["wid"]);
    assert_eq!(fake.commits().len(), 2, "the seeded item and one commit");
}

/// The modeled store replies at send time + `after` if that time is at or before the deadline; otherwise the request
/// ends silently. `took` records the modeled duration of each call.
struct AnswersAfter {
    table: FakeTable,
    after: Duration,
    took: Arc<Mutex<Vec<Duration>>>,
}

impl Wire for AnswersAfter {
    fn send(&self, request: &Request<'_>, deadline: Instant) -> Result<Reply, Lost> {
        let left = deadline.saturating_duration_since(Instant::now());
        self.took.lock().unwrap().push(self.after.min(left));
        if self.after <= left {
            return self.table.send(request, deadline);
        }
        Err(Lost {
            at: LostAt::Exchange,
            step: None,
            kind: std::io::ErrorKind::TimedOut,
        })
    }
}

#[test]
fn a_store_that_answers_in_900_ms_passes_a_stated_500_ms_only_where_the_class_keeps_its_own_second()
{
    use kestrike::storage::store::{Ask, Pace};
    let stated = Duration::from_millis(500);
    let owned = DYNAMODB.within(500_000).expect("a second ask has 250 ms");
    let called = |deadline: Duration, asks: &[Ask]| {
        let fake = FakeTable::new();
        fake.seed("shard#7", 4, b"old", [9; 16]);
        let took = Arc::new(Mutex::new(Vec::new()));
        let wire = AnswersAfter {
            table: fake,
            after: Duration::from_millis(900),
            took: Arc::clone(&took),
        };
        let mut table = table_at(wire, "fake", deadline);
        let write = step();
        let asked = [("shard#7".to_owned(), &write)];
        let ends: Vec<_> = (asks.iter())
            .map(|ask| table.write_asked(&asked, *ask))
            .collect();
        let took = took.lock().unwrap().clone();
        (
            ends,
            took,
            kestrike::storage::store::dynamo::Exchange::request_us(&table),
        )
    };
    let (ends, took, states) = called(DYNAMODB.deadline, &[Ask::Full]);
    assert_eq!(ends[0].0, [Ok(Version::new(5).unwrap())]);
    assert!(took[0] > stated, "the call passes the 500 ms: {took:?}");
    assert_eq!(states, Some(1_000_000));
    let (ends, took, states) = called(owned.deadline, &[Ask::Full]);
    assert_eq!(ends[0].0, [Err(Fault::Transport)], "unknown");
    assert!(took[0] <= stated, "{took:?}");
    assert_eq!(states, Some(500_000));
    let (ends, took, _) = called(owned.deadline, &[Ask::Short, Ask::Rest]);
    assert_eq!(
        ends,
        [
            (vec![Err(Fault::Transport)], Pace::Silent),
            (vec![Err(Fault::Transport)], Pace::Slow)
        ]
    );
    assert!(
        took[0] <= crate::ASK && took[1] <= stated,
        "both asks end inside the stated 500 ms of the first one's start: {took:?}"
    );
}

#[test]
fn a_second_ask_with_nothing_left_of_the_deadline_sends_no_request() {
    use kestrike::storage::store::{Ask, Pace};
    let short = Duration::from_millis(40);
    let (fake, limits, mut table) = limited(short);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    fake.plant(Plant::Lose { apply: true });
    assert_eq!(
        table.write_asked(&asked, Ask::Short),
        (vec![Err(Fault::Transport)], Pace::Silent)
    );
    thread::sleep(short + Duration::from_millis(10));
    assert_eq!(
        table.write_asked(&asked, Ask::Rest),
        (vec![Err(Fault::Unsent)], Pace::Slow)
    );
    assert_eq!(
        limits.lock().unwrap().len(),
        1,
        "one request reached the wire"
    );
    assert_eq!(puts(&fake).len(), 1);
}

fn throttling() -> Plant {
    Plant::Reply {
        apply: false,
        status: 400,
        body: r#"{"__type":"com.amazonaws.dynamodb.v20120810#ThrottlingException"}"#.to_owned(),
    }
}

#[test]
fn each_ask_behind_a_throttled_ask_ends_at_the_first_ask_s_deadline() {
    use kestrike::storage::store::{Ask, Pace};
    let (fake, limits, mut table) = limited(DEADLINE);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    fake.plant(throttling());
    fake.plant(throttling());
    let before = Instant::now();
    let first = table.write_asked(&asked, Ask::Full);
    let after = Instant::now();
    assert!(
        matches!(&first.0[..], [Err(Fault::Error(code))] if classify(code) == Outcome::Throttled)
    );
    assert_eq!(first.1, Pace::Slow);
    thread::sleep(Duration::from_millis(20));
    let second = table.write_asked(&asked, Ask::Rest);
    assert!(
        matches!(&second.0[..], [Err(Fault::Error(code))] if classify(code) == Outcome::Throttled)
    );
    thread::sleep(Duration::from_millis(20));
    let third = table.write_asked(&asked, Ask::Rest);
    assert_eq!(third.0, [Ok(Version::new(5).unwrap())]);
    let limits = limits.lock().unwrap().clone();
    let slack = Duration::from_millis(1);
    for (ask, limit) in limits.iter().enumerate() {
        assert!(
            before + DEADLINE <= *limit && *limit <= after + DEADLINE + slack,
            "ask {ask} ends {:?} behind the first ask's start",
            *limit - before
        );
    }
    let sent = puts(&fake);
    assert_eq!(sent.len(), 3);
    for attribute in ["pk", "ver", "val"] {
        assert_eq!(sent[0]["Item"][attribute], sent[1]["Item"][attribute]);
        assert_eq!(sent[0]["Item"][attribute], sent[2]["Item"][attribute]);
    }
    assert_eq!(fake.commits().len(), 2, "the seeded item and one commit");
}

#[test]
fn an_ask_behind_a_throttled_ask_with_nothing_left_of_the_deadline_sends_no_request() {
    use kestrike::storage::store::{Ask, Pace};
    let short = Duration::from_millis(40);
    let (fake, limits, mut table) = limited(short);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    fake.plant(throttling());
    let first = table.write_asked(&asked, Ask::Full);
    assert!(
        matches!(&first.0[..], [Err(Fault::Error(code))] if classify(code) == Outcome::Throttled)
    );
    thread::sleep(short + Duration::from_millis(10));
    assert_eq!(
        table.write_asked(&asked, Ask::Rest),
        (vec![Err(Fault::Unsent)], Pace::Slow)
    );
    assert_eq!(
        limits.lock().unwrap().len(),
        1,
        "one request reached the wire"
    );
    assert_eq!(puts(&fake).len(), 1);
}

#[test]
fn a_full_ask_behind_a_throttled_ask_takes_a_deadline_of_its_own() {
    use kestrike::storage::store::Ask;
    let (fake, limits, mut table) = limited(DEADLINE);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    fake.plant(throttling());
    let _ = table.write_asked(&asked, Ask::Full);
    thread::sleep(Duration::from_millis(30));
    let before = Instant::now();
    let second = table.write_asked(&asked, Ask::Full);
    assert_eq!(second.0, [Ok(Version::new(5).unwrap())]);
    let limits = limits.lock().unwrap().clone();
    assert!(
        before + DEADLINE <= limits[1],
        "the second full ask ends a whole deadline behind its own start"
    );
}

#[test]
fn a_pause_that_would_reach_a_throttled_ask_s_deadline_is_refused_with_no_sleep() {
    use kestrike::storage::store::Ask;
    let short = Duration::from_millis(200);
    let (fake, limits, mut table) = limited(short);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    fake.plant(throttling());
    let first = table.write_asked(&asked, Ask::Full);
    assert!(
        matches!(&first.0[..], [Err(Fault::Error(code))] if classify(code) == Outcome::Throttled)
    );
    let inside = Instant::now();
    assert!(
        table.pause(10_000).is_some(),
        "a pause that ends inside the deadline is taken"
    );
    assert!(inside.elapsed() >= Duration::from_millis(10));
    let refused = Instant::now();
    assert_eq!(
        table.pause(400_000),
        None,
        "the wrong form sleeps 400 ms, past a deadline of 200 ms"
    );
    assert!(refused.elapsed() < Duration::from_millis(100));
    let second = table.write_asked(&asked, Ask::Rest);
    assert_eq!(second.0, [Ok(Version::new(5).unwrap())]);
    assert_eq!(limits.lock().unwrap().len(), 2);
}

#[test]
fn a_pause_shorter_than_the_deadline_is_refused_where_it_would_cross_it() {
    use kestrike::storage::store::Ask;
    let short = Duration::from_millis(200);
    let (fake, limits, mut table) = limited(short);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    fake.plant(throttling());
    let first = table.write_asked(&asked, Ask::Full);
    assert!(
        matches!(&first.0[..], [Err(Fault::Error(code))] if classify(code) == Outcome::Throttled)
    );
    assert!(
        table.pause(120_000).is_some(),
        "a pause that ends 120 ms behind the first ask's start is taken"
    );
    let refused = Instant::now();
    assert_eq!(
        table.pause(120_000),
        None,
        "the wrong form counts the deadline from the pause's start and sleeps to 240 ms"
    );
    assert!(refused.elapsed() < Duration::from_millis(60));
    let second = table.write_asked(&asked, Ask::Rest);
    assert_eq!(second.0, [Ok(Version::new(5).unwrap())]);
    assert_eq!(limits.lock().unwrap().len(), 2);
}

#[test]
fn a_pause_behind_a_committed_ask_is_taken_whole_and_a_zero_pause_reads_the_clock() {
    use kestrike::storage::store::Ask;
    let short = Duration::from_millis(40);
    let (fake, _, mut table) = limited(short);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    let committed = table.write_asked(&asked, Ask::Full);
    assert_eq!(committed.0, [Ok(Version::new(5).unwrap())]);
    let whole = Instant::now();
    assert!(
        table.pause(60_000).is_some(),
        "the wrong form bounds a pause by the last ask's start whatever its reply"
    );
    assert!(whole.elapsed() >= Duration::from_millis(60));
    let again = [("shard#7".to_owned(), &write)];
    fake.plant(throttling());
    let throttled = table.write_asked(&again, Ask::Full);
    assert!(
        matches!(&throttled.0[..], [Err(Fault::Error(code))] if classify(code) == Outcome::Throttled)
    );
    thread::sleep(short + Duration::from_millis(10));
    assert!(
        table.pause(0).is_some(),
        "a zero pause behind a spent deadline returns the clock"
    );
}

#[test]
fn a_full_ask_takes_the_service_deadline_and_reads_brisk_only_where_it_commits() {
    use kestrike::storage::store::{Ask, Pace};
    let (fake, limits, mut table) = limited(DEADLINE);
    let write = step();
    let asked = [("shard#7".to_owned(), &write)];
    let before = Instant::now();
    let first = table.write_asked(&asked, Ask::Full);
    let after = Instant::now();
    assert_eq!(first, (vec![Ok(Version::new(5).unwrap())], Pace::Brisk));
    let limit = limits.lock().unwrap()[0];
    assert!(before + DEADLINE <= limit && limit <= after + DEADLINE);
    let refused = table.write_asked(&asked, Ask::Short);
    assert_eq!(
        refused,
        (
            vec![Err(Fault::Error(CONDITION_FAILED.to_owned()))],
            Pace::Slow
        )
    );
    fake.plant(Plant::Lose { apply: false });
    let lost = table.write_asked(&asked, Ask::Full);
    assert_eq!(
        lost,
        (vec![Err(Fault::Transport)], Pace::Slow),
        "a lost reply outside a short ask is no silence"
    );
    assert_eq!(puts(&fake).len(), 3);
}

#[test]
fn a_short_ask_beside_page_writes_gives_250_ms_to_the_last_write_alone() {
    use kestrike::storage::store::{Ask, Pace};
    let (fake, limits, mut table) = limited(DEADLINE);
    let (create, write) = (Write::Create(b"page".to_vec()), step());
    let asked = [
        ("page#7#0".to_owned(), &create),
        ("page#7#1".to_owned(), &create),
        ("shard#7".to_owned(), &write),
    ];
    let before = Instant::now();
    let (written, pace) = table.write_asked(&asked, Ask::Short);
    let after = Instant::now();
    assert_eq!(
        written,
        [
            Ok(Version::FIRST),
            Ok(Version::FIRST),
            Ok(Version::new(5).unwrap())
        ]
    );
    assert_eq!(pace, Pace::Brisk);
    let limits = limits.lock().unwrap().clone();
    assert_eq!(limits.len(), 3);
    for page in &limits[..2] {
        assert!(before + DEADLINE <= *page && *page <= after + DEADLINE);
    }
    assert!(before + crate::ASK <= limits[2] && limits[2] <= after + crate::ASK);
    let sent = puts(&fake);
    assert!(
        sent.iter()
            .all(|put| put["ReturnConsumedCapacity"] == "TOTAL"),
        "the writes of a call ask for their capacity, as `write_all` sends them"
    );
}

#[test]
fn a_table_counts_each_call_over_150_ms_and_keeps_the_longest_of_sixty_minutes() {
    use kestrike::storage::store::CallTimes;
    const MINUTE_US: u64 = 60_000_000;
    let mut calls = super::Calls::NONE;
    assert_eq!(calls.times(0), CallTimes::default());
    calls.note(MINUTE_US / 2, 150_000);
    assert_eq!(
        calls.times(MINUTE_US / 2).slow,
        0,
        "150 ms is not over 150 ms"
    );
    calls.note(MINUTE_US / 2, 150_001);
    calls.note(5 * MINUTE_US + 7, 900_000);
    calls.note(6 * MINUTE_US, 40_000);
    let times = |slow, longest_us| CallTimes { slow, longest_us };
    assert_eq!(calls.times(6 * MINUTE_US), times(2, 900_000));
    assert_eq!(
        calls.times(64 * MINUTE_US + MINUTE_US - 1),
        times(2, 900_000),
        "the call of minute 5 stands through minute 64"
    );
    assert_eq!(
        calls.times(65 * MINUTE_US),
        times(2, 40_000),
        "and is out in minute 65, where the call of minute 6 stands"
    );
    calls.note(65 * MINUTE_US + 1, 3_000);
    assert_eq!(calls.times(66 * MINUTE_US), times(2, 3_000));
    assert_eq!(calls.times(125 * MINUTE_US), times(2, 0));
}

#[test]
fn a_table_times_its_calls_and_a_store_client_over_it_reads_them() {
    let fake = FakeTable::new();
    let mut client = over(&fake);
    let times = client.call_times().expect("a table times its calls");
    assert_eq!(times.slow, 0);
    let created = client.create_shard(record());
    assert!(created.is_ok(), "{:?}", created.err());
    assert_eq!(client.call_times().map(|times| times.slow), Some(0));
}

/// The keys `k000` to `k<count - 1>`, in the order of their bytes, each seeded as an item of one byte.
fn seeded_keys(fake: &FakeTable, count: usize) -> Vec<String> {
    let keys: Vec<String> = (0..count).map(|at| format!("k{at:03}")).collect();
    for key in &keys {
        fake.seed(key, 1, b"v", [0; 16]);
    }
    keys
}

/// Reads every page of `table`'s keys, each behind the key the page before named, and returns the pages'
/// keys with the count of each page.
fn every_key(table: &mut Table<FakeTable, Manual>) -> (Vec<String>, Vec<usize>) {
    let (mut keys, mut sizes) = (Vec::new(), Vec::new());
    let mut behind: Option<String> = None;
    loop {
        let page = table.keys(behind.as_deref()).unwrap();
        sizes.push(page.keys.len());
        keys.extend(page.keys);
        match page.next {
            Some(next) => behind = Some(next),
            None => return (keys, sizes),
        }
    }
}

/// A table of 600 items gives its keys in three pages of 256, 256 and 88, each read behind the last key of
/// the page before, and a table of 512 in two full pages and an empty third one, which alone ends the
/// reading: a full page names a key to go on from also where no item follows it. Each request is one
/// strongly consistent `Scan` that projects `pk` under a limit of 256. A reader that took a page's keys for
/// the whole table, or an empty page for one with a key behind it, would return other keys.
#[test]
fn keys_reads_a_table_page_by_page_behind_the_key_each_page_names_to_the_page_that_names_none() {
    for (count, pages) in [
        (600, vec![256, 256, 88]),
        (512, vec![256, 256, 0]),
        (0, vec![0]),
    ] {
        let fake = FakeTable::new();
        let seeded = seeded_keys(&fake, count);
        let mut table = opened(&fake);
        let (keys, sizes) = every_key(&mut table);
        assert_eq!(sizes, pages, "{count} items");
        assert_eq!(keys, seeded, "{count} items");
        let requests = fake.requests();
        let scans: Vec<&Value> = (requests.iter())
            .filter(|(action, _)| action == "Scan")
            .map(|(_, body)| body)
            .collect();
        assert_eq!(scans.len(), pages.len(), "{count} items");
        let mut behind = vec![Value::Null];
        behind
            .extend((1..pages.len()).map(|page| json!({ "pk": { "S": seeded[page * 256 - 1] } })));
        for (scan, behind) in scans.iter().zip(behind) {
            let mut expected = json!({
                "TableName": NAME,
                "ConsistentRead": true,
                "ProjectionExpression": "pk",
                "Limit": 256,
            });
            if !behind.is_null() {
                expected["ExclusiveStartKey"] = behind;
            }
            assert_eq!(**scan, expected, "{count} items");
        }
    }
}

/// A page that holds no key and names a key to go on from is a page, and it does not end the table: the
/// reading goes on behind that key. A reader that stopped at an empty item list would miss `k000`.
#[test]
fn an_empty_page_that_names_a_key_to_go_on_from_does_not_end_the_table() {
    let fake = FakeTable::new();
    let seeded = seeded_keys(&fake, 1);
    let mut table = opened(&fake);
    let empty = json!({ "Items": [], "Count": 0, "ScannedCount": 9, "LastEvaluatedKey": { "pk": { "S": "a" } } });
    fake.plant(Plant::Reply {
        apply: false,
        status: 200,
        body: empty.to_string(),
    });
    let page = table.keys(None).unwrap();
    assert_eq!(
        (page.keys.as_slice(), page.next.as_deref()),
        (&[][..], Some("a"))
    );
    fake.plant(Plant::Reply {
        apply: false,
        status: 200,
        body: empty.to_string(),
    });
    let (keys, sizes) = every_key(&mut table);
    assert_eq!((keys, sizes), (seeded, vec![0, 1]));
}

/// A reply that is no page of keys is a transport fault, so its reader takes the table as not read: `Items`
/// that is no list, an item with a second member or with a `pk` of another type, a `Count` that is absent
/// or differs from the items, a key to go on from that is no object of one string `pk`, and a reply that
/// holds another action's result. A lost reply is a transport fault too, and a coded 4xx keeps its code.
#[test]
fn a_scan_reply_that_is_no_page_of_keys_is_a_transport_fault_and_a_refusal_keeps_its_code() {
    let fake = FakeTable::new();
    seeded_keys(&fake, 2);
    let mut table = opened(&fake);
    let item = json!({ "pk": { "S": "k000" } });
    let replies = [
        json!({ "Items": { "pk": { "S": "k000" } }, "Count": 1 }),
        json!({ "Items": [{ "pk": { "S": "k000" }, "ver": { "N": "1" } }], "Count": 1 }),
        json!({ "Items": [{ "pk": { "N": "7" } }], "Count": 1 }),
        json!({ "Items": [item] }),
        json!({ "Items": [item], "Count": 2 }),
        json!({ "Items": [item], "Count": 1, "LastEvaluatedKey": "k000" }),
        json!({ "Items": [item], "Count": 1, "LastEvaluatedKey": { "pk": { "S": "k000" }, "sk": { "S": "a" } } }),
        json!({ "Items": [item], "Count": 1, "Item": item }),
        json!({ "Count": 0 }),
    ];
    for reply in replies {
        fake.plant(Plant::Reply {
            apply: false,
            status: 200,
            body: reply.to_string(),
        });
        assert_eq!(table.keys(None), Err(Fault::Transport), "{reply}");
    }
    fake.plant(Plant::Lose { apply: true });
    assert_eq!(table.keys(None), Err(Fault::Transport));
    let denied = "com.amazon.coral.service#AccessDeniedException";
    fake.plant(Plant::Reply {
        apply: false,
        status: 400,
        body: json!({ "__type": denied, "message": "no dynamodb:Scan" }).to_string(),
    });
    assert_eq!(table.keys(None), Err(Fault::Error(denied.to_owned())));
    let page = table.keys(None).unwrap();
    assert_eq!(page.keys, ["k000", "k001"]);
    assert_eq!(page.next, None);
}
