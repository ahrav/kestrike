use std::io::ErrorKind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use kestrike::failover::attachments::{ControlPlane, Unlisted};
use kestrike::failover::records::{Layout, VolumeId};
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
use kestrike::failover::zone_loop::sources::{ListedVolume, VolumeSource};

use super::{Volumes, ZONE_VOLUMES};
use crate::client::{Client, Stage};
use crate::config::EC2;
use crate::credentials::Role;
use crate::ec2::LAYOUT_TAG;
use crate::ec2::error_code;
use crate::ec2::pages::{Refusal, ZoneListing};
use crate::ec2::replay::{
    Answer, Delayed, NAMED, OTHER, Replay, ZONE, adverse, answers, assert_each_fault_unlisted,
    assert_paged, assert_zone_names, client, client_in, edited, fixture, held, listing,
    listing_named, listing_of, misnamed, naming, ok, one_renamed, prepended, unusable, without_row,
};
use crate::loopback::{
    Answer as LoopbackAnswer, Manual, Resend, origin, reply, reset, serve, silent, slow_metadata,
};
use crate::wire::{Https, LostAt, Wire};

const VOLUME: &str = "vol-0a1b2c3d4e5f60718";
const DEADLINE: Duration = Duration::from_secs(1);

fn volume() -> VolumeId {
    VolumeId::new(VOLUME).unwrap()
}

fn volumes<W: Wire>(wire: W, host: &str) -> Volumes<W, Manual> {
    Volumes::new(client(wire, host, DEADLINE)).unwrap()
}

fn list(answer: Answer) -> (Result<Vec<String>, Unlisted>, Replay) {
    let replay = Replay::new([answer]);
    let outcome = volumes(replay.clone(), "fake").attachments(&volume());
    (outcome, replay)
}

/// The authored reply, in the shape the EC2 API reference documents, holds
/// eight attachment records: one in each of the five attachment states, one
/// without an instance ID, one whose instance ID is not canonical, and one
/// with two instance IDs. The listing keeps all eight in reply order, the
/// records without exactly one ID as the empty placeholder and the
/// non-canonical one as written, so `attachments::check` reads each of them.
#[test]
fn a_listing_holds_every_attachment_record_in_reply_order() {
    let (outcome, replay) = list(ok(&fixture("describe-volumes-attachments.xml")));
    assert_eq!(
        outcome.unwrap(),
        [
            "i-0123456789abcdef0",
            "i-0fedcba9876543210",
            "i-1a2b3c4d",
            "i-0aaaabbbbccccdddd",
            "i-0eeeeffff00001111",
            "",
            "I-0123&456789ABCDEF",
            "",
        ]
    );
    assert_eq!(replay.actions(), ["DescribeVolumes"]);
    let sent = replay.sent();
    assert_eq!(
        sent[0].body,
        format!("Action=DescribeVolumes&Version=2016-11-15&VolumeId.1={VOLUME}")
    );
    let content_type = sent[0]
        .headers
        .iter()
        .find(|(name, _)| name == "content-type")
        .map(|(_, value)| value.as_str());
    assert_eq!(
        content_type,
        Some("application/x-www-form-urlencoded; charset=utf-8")
    );
}

/// Two adjacent records that name one instance, in different states, list
/// as two entries in reply order, and a record whose instance ID holds an
/// element, and a record that holds text beside its elements, each list as
/// the empty placeholder.
#[test]
fn adjacent_records_of_one_instance_and_a_nested_id_each_list_once() {
    let reply = fixture("describe-volumes-attachments.xml")
        .replacen("i-0fedcba9876543210", "i-0123456789abcdef0", 1)
        .replacen("i-1a2b3c4d<", "i-1a2b3c4d<b/><", 1)
        .replacen(
            "<instanceId>i-0eeeeffff00001111",
            "text<instanceId>i-0eeeeffff00001111",
            1,
        );
    assert_eq!(
        list(ok(&reply)).0.unwrap(),
        [
            "i-0123456789abcdef0",
            "i-0123456789abcdef0",
            "",
            "i-0aaaabbbbccccdddd",
            "",
            "",
            "I-0123&456789ABCDEF",
            "",
        ]
    );
}

/// An empty attachment set lists no record beside each documented state
/// other than `in-use`. Beside `in-use` the volume holds an attachment the
/// reply leaves out, which lists as one empty entry, an attachment whose
/// instance cannot be read; `attachments::check` reads it as foreign. Beside
/// an undocumented state or no state the reply is unlisted after its one
/// request.
#[test]
fn a_volume_with_an_empty_attachment_set_lists_no_record_unless_it_reads_in_use() {
    use kestrike::failover::attachments::{InstanceId, Mismatch, check};
    let reply = fixture("describe-volumes-attachments.xml");
    let start = reply.find("<attachmentSet>").unwrap();
    let end = reply.find("</attachmentSet>").unwrap() + "</attachmentSet>".len();
    let own = "<status>in-use</status>";
    for set in ["<attachmentSet/>", "<attachmentSet></attachmentSet>"] {
        let empty = format!("{}{set}{}", &reply[..start], &reply[end..]);
        assert_eq!(empty.matches(own).count(), 1);
        for state in ["creating", "available", "deleting", "deleted", "error"] {
            let stated = empty.replace(own, &format!("<status>{state}</status>"));
            assert_eq!(list(ok(&stated)).0, Ok(Vec::new()), "{set} {state}");
        }
        let (listed, replay) = list(ok(&empty));
        assert_eq!(listed, Ok(vec![String::new()]), "{set}");
        assert_eq!(replay.actions(), ["DescribeVolumes"], "{set}");
        let own_instance = InstanceId::new("i-0123456789abcdef0").unwrap();
        let peers: [InstanceId; 0] = [];
        assert_eq!(
            check(&listed.unwrap(), &own_instance, &peers),
            Err(Mismatch::Foreign(String::new())),
            "{set}"
        );
        for state in ["<status>optimizing</status>", "<status/>", ""] {
            let (listed, replay) = list(ok(&empty.replace(own, state)));
            assert_eq!(listed, Err(Unlisted), "{set} {state}");
            assert_eq!(replay.actions(), ["DescribeVolumes"], "{set} {state}");
        }
    }
}

/// An entry is its record's instance ID text byte for byte: an ID padded
/// with whitespace and an ID in upper case list as written, so
/// `attachments::check` reads the padded copy of its own instance's ID as
/// foreign. A record lists whatever it holds beside its ID: a record in a
/// state outside the documented five, a record without a state, and a
/// record that names another volume each list.
#[test]
fn a_record_lists_its_id_as_written_whatever_else_it_holds() {
    use kestrike::failover::attachments::{InstanceId, Mismatch, check};
    let mut reply = fixture("describe-volumes-attachments.xml")
        .replacen(
            "<instanceId>i-0123456789abcdef0<",
            "<instanceId> i-0123456789abcdef0\n<",
            1,
        )
        .replacen("i-0fedcba9876543210", "I-0FEDCBA9876543210", 1)
        .replacen(
            "<status>attaching</status>",
            "<status>migrating</status>",
            1,
        )
        .replacen("<status>detaching</status>", "", 1);
    let busy = reply.find("<instanceId>i-0eeeeffff00001111").unwrap();
    let named = reply[..busy].rfind(VOLUME).unwrap();
    reply.replace_range(named..named + VOLUME.len(), "vol-0bbbbccccddddeeee");
    let listed = list(ok(&reply)).0.unwrap();
    assert_eq!(
        listed,
        [
            " i-0123456789abcdef0\n",
            "I-0FEDCBA9876543210",
            "i-1a2b3c4d",
            "i-0aaaabbbbccccdddd",
            "i-0eeeeffff00001111",
            "",
            "I-0123&456789ABCDEF",
            "",
        ]
    );
    let own = InstanceId::new("i-0123456789abcdef0").unwrap();
    let peers: [InstanceId; 0] = [];
    assert_eq!(
        check(&listed, &own, &peers),
        Err(Mismatch::Foreign(" i-0123456789abcdef0\n".to_owned()))
    );
}

/// The listing holds the volume's records whatever the volume's own
/// state: a volume in each documented state, in an undocumented one, and
/// without a state lists all eight records, and in each of those states a
/// volume without its attachment set is unlisted.
#[test]
fn a_volume_in_any_state_lists_every_record() {
    let reply = fixture("describe-volumes-attachments.xml");
    let own = "<status>in-use</status>";
    assert_eq!(reply.matches(own).count(), 1);
    let expected = list(ok(&reply)).0.unwrap();
    assert_eq!(expected.len(), 8);
    for state in [
        "<status>creating</status>",
        "<status>available</status>",
        "<status>deleting</status>",
        "<status>deleted</status>",
        "<status>error</status>",
        "<status>optimizing</status>",
        "",
    ] {
        let stated = reply.replace(own, state);
        let listed = list(ok(&stated)).0;
        assert_eq!(listed.as_ref(), Ok(&expected), "{state}");
        let setless = stated.replace("attachmentSet>", "attachmentList>");
        assert_eq!(list(ok(&setless)).0, Err(Unlisted), "{state}");
    }
}

/// The listing reads a reply by the elements it names and holds every
/// record of a long set: a reply for a volume with a short ID, with
/// elements the adapter does not read at each level, and with forty
/// records lists forty entries in reply order.
#[test]
fn a_long_set_with_unread_elements_lists_every_record() {
    let short = VolumeId::new("vol-1a2b3c4d").unwrap();
    let unread = "<futureField><nested>x</nested></futureField>";
    let ids: Vec<String> = (1..=40).map(|at| format!("i-{at:017x}")).collect();
    let records: String = ids
        .iter()
        .map(|id| {
            format!("<item>{unread}<instanceId>{id}</instanceId><status>attached</status></item>")
        })
        .collect();
    let reply = format!(
        "<DescribeVolumesResponse>{unread}<volumeSet><item>{unread}<volumeId>vol-1a2b3c4d</volumeId><status>in-use</status><attachmentSet>{records}</attachmentSet></item></volumeSet></DescribeVolumesResponse>"
    );
    let replay = Replay::new([ok(&reply)]);
    let listed = volumes(replay.clone(), "fake").attachments(&short);
    assert_eq!(listed, Ok(ids));
    assert_eq!(
        replay.sent()[0].body,
        "Action=DescribeVolumes&Version=2016-11-15&VolumeId.1=vol-1a2b3c4d"
    );
}

/// Each read of one adapter sends its own request and lists only its own
/// reply: a changed listing replaces the earlier one, a read that fails
/// after a good read is unlisted, and the read after it lists again.
#[test]
fn each_read_lists_its_own_reply_and_a_failed_read_is_unlisted() {
    let first = fixture("describe-volumes-attachments.xml");
    let start = first.find("<attachmentSet>").unwrap();
    let end = first.find("</attachmentSet>").unwrap() + "</attachmentSet>".len();
    let record =
        "<item><instanceId>i-0aaaabbbbccccdddd</instanceId><status>attached</status></item>";
    let second = format!(
        "{}<attachmentSet>{record}</attachmentSet>{}",
        &first[..start],
        &first[end..]
    );
    let replay = Replay::new([
        ok(&first),
        ok(&second),
        Answer::Reply(503, fixture("request-limit-exceeded.xml")),
        ok(&second),
        ok(&first),
    ]);
    let mut volumes = volumes(replay.clone(), "fake");
    let one = Ok(vec!["i-0aaaabbbbccccdddd".to_owned()]);
    let mut starts = vec![Instant::now()];
    assert_eq!(volumes.attachments(&volume()).map(|all| all.len()), Ok(8));
    assert_eq!(replay.sent().len(), 1);
    starts.push(Instant::now());
    assert_eq!(volumes.attachments(&volume()), one);
    assert_eq!(replay.sent().len(), 2);
    starts.push(Instant::now());
    assert_eq!(volumes.attachments(&volume()), Err(Unlisted));
    assert_eq!(replay.sent().len(), 3);
    starts.push(Instant::now());
    assert_eq!(volumes.attachments(&volume()), one);
    starts.push(Instant::now());
    assert_eq!(volumes.attachments(&volume()).map(|all| all.len()), Ok(8));
    let end = Instant::now();
    let sent = replay.sent();
    assert_eq!(sent.len(), 5);
    assert!(sent.iter().all(|request| request.body == sent[0].body));
    for (request, start) in sent.iter().zip(&starts) {
        assert!(*start + DEADLINE <= request.deadline && request.deadline <= end + DEADLINE);
    }
}

/// Each adverse reply leaves the volume unlisted after its one request: an
/// error code of each class, a lost exchange, and 200 replies that do not
/// show exactly the requested volume's whole attachment set.
#[test]
fn every_adverse_reply_is_unlisted_after_one_request() {
    let reply = fixture("describe-volumes-attachments.xml");
    let page = |token: &str| {
        reply.replace(
            "</volumeSet>",
            &format!("</volumeSet>\n    <nextToken>{token}</nextToken>"),
        )
    };
    let start = reply.find("<item>").unwrap();
    let end = reply.rfind("</volumeSet>").unwrap();
    let item = &reply[start..end];
    let cases = [
        (
            "not found",
            Answer::Reply(400, fixture("invalid-volume-not-found.xml")),
        ),
        ("redirect", Answer::Reply(307, String::new())),
        (
            "error document on a 200",
            ok(&fixture("request-limit-exceeded.xml")),
        ),
        ("paginated", ok(&page("AAEAAexample+token/=="))),
        ("nested token", ok(&page("<token>a</token>"))),
        ("a listing on a 201", Answer::Reply(201, reply.clone())),
        (
            "another action's root",
            ok(&reply.replace("DescribeVolumesResponse", "DescribeVolumeStatusResponse")),
        ),
        (
            "text in the attachment set",
            ok(&reply.replacen("<attachmentSet>", "<attachmentSet>text", 1)),
        ),
        ("empty volume set", ok(&reply.replace(item, ""))),
        (
            "another volume",
            ok(&reply.replace(VOLUME, "vol-0bbbbccccddddeeee")),
        ),
        (
            "a volume ID one digit longer",
            ok(&reply.replace(VOLUME, &format!("{VOLUME}9"))),
        ),
        (
            "a volume ID that differs in its last digit",
            ok(&reply.replace(VOLUME, "vol-0a1b2c3d4e5f60719")),
        ),
        (
            "the volume ID in upper case",
            ok(&reply.replace(VOLUME, &VOLUME.to_uppercase())),
        ),
        (
            "the volume ID padded with a space",
            ok(&reply.replace(VOLUME, &format!("{VOLUME} "))),
        ),
        (
            "a root in another letter case",
            ok(&reply.replace("DescribeVolumesResponse", "describeVolumesResponse")),
        ),
        (
            "a volume set named in another letter case",
            ok(&reply.replace("volumeSet>", "VolumeSet>")),
        ),
        (
            "an attachment set named in another letter case",
            ok(&reply.replace("attachmentSet>", "AttachmentSet>")),
        ),
        (
            "a volume ID element named in another letter case",
            ok(&reply.replace("volumeId>", "VolumeId>")),
        ),
        ("two volumes", ok(&reply.replace(item, &item.repeat(2)))),
        (
            "no attachment set",
            ok(&reply.replace("attachmentSet>", "attachmentList>")),
        ),
        (
            "truncated",
            ok(&reply[..reply.floor_char_boundary(reply.len() / 2)]),
        ),
        (
            "text in the response root",
            ok(&reply.replacen("<requestId>", "text<requestId>", 1)),
        ),
        ("empty body", ok("")),
    ];
    let mut ran = 0;
    for (name, answer) in adverse(&reply).into_iter().chain(cases) {
        let (outcome, replay) = list(answer);
        assert_eq!(outcome, Err(Unlisted), "{name}");
        assert_eq!(replay.sent().len(), 1, "{name}");
        ran += 1;
    }
    assert_eq!(ran, 31);
}

/// A reply of any status but 200 is unlisted whatever its body, the
/// volume's own listing included, and so is a call lost in any way before
/// or after its first request byte. Each read sends one request, so no
/// status and no kind of loss is sent again.
#[test]
fn every_other_status_and_every_lost_call_is_unlisted_after_one_request() {
    let (names, answers): (Vec<String>, Vec<Answer>) =
        unusable(&fixture("describe-volumes-attachments.xml"))
            .into_iter()
            .unzip();
    let replay = Replay::new(answers);
    let mut volumes = volumes(replay.clone(), "fake");
    for (at, name) in names.iter().enumerate() {
        assert_eq!(volumes.attachments(&volume()), Err(Unlisted), "{name}");
        assert_eq!(replay.count(), at + 1, "{name}");
    }
}

#[test]
fn the_authored_error_replies_carry_their_codes() {
    for (name, code) in [
        ("invalid-volume-not-found.xml", "InvalidVolume.NotFound"),
        ("request-limit-exceeded.xml", "RequestLimitExceeded"),
        ("internal-error.xml", "InternalError"),
        ("unauthorized-operation.xml", "UnauthorizedOperation"),
    ] {
        assert_eq!(
            error_code(fixture(name).as_bytes()).as_deref(),
            Some(code),
            "{name}"
        );
    }
    let listing = fixture("describe-volumes-attachments.xml");
    assert_eq!(error_code(listing.as_bytes()), None);
}

/// Under each scripted transport fault and reply of the client tests, a
/// listing reads as unlisted after one send that ends as the fault
/// scripts, within the deadline plus the wire's slack.
#[test]
fn every_scripted_fault_is_unlisted_with_at_most_one_request() {
    assert_each_fault_unlisted(Duration::from_millis(500), |client| {
        Volumes::new(client).unwrap().attachments(&volume())
    });
}

/// The control for the sweep's count check: a sweep that judged every
/// scripted fault but the last one fails `assert_swept`.
#[test]
#[should_panic(expected = "30 faults, expected 31")]
fn a_sweep_one_fault_short_of_the_table_fails_the_count_check() {
    let table = crate::loopback::faults(Duration::from_millis(500));
    let mut ran: Vec<_> = (table.iter())
        .map(|fault| crate::ec2::replay::fault_class(&fault.expect))
        .collect();
    crate::ec2::replay::assert_swept(&ran);
    ran.pop();
    crate::ec2::replay::assert_swept(&ran);
}

/// The control for the one-attempt check: a wire that sends again after a
/// reset makes the server read two requests, and the check fails.
#[test]
fn a_wire_that_sends_again_fails_the_one_attempt_check() {
    let once = reset();
    let outcome = volumes(Https::plain(), &once.host).attachments(&volume());
    assert_eq!(outcome, Err(Unlisted));
    assert_eq!(once.one_attempt(), Ok(()));
    let twice = reset();
    let outcome = volumes(Resend(Https::plain()), &twice.host).attachments(&volume());
    assert_eq!(outcome, Err(Unlisted));
    assert_eq!(
        twice.one_attempt(),
        Err("reset after the request: 2 requests, expected 1".to_owned())
    );
}

fn zoned<W: Wire>(client: Client<W, Manual>, pages: u16) -> Volumes<W, Manual, ZoneListing> {
    Volumes::new(client)
        .unwrap()
        .for_zone(listing(pages))
        .unwrap()
}

/// The five authored pages of a zone read: three `DescribeVolumes` pages,
/// then two `DescribeVolumeStatus` pages.
fn zone_bodies() -> Vec<String> {
    let volumes = (1..=3).map(|page| fixture(&format!("describe-volumes-zone-{page}.xml")));
    let statuses = (1..=2).map(|page| fixture(&format!("describe-volume-status-zone-{page}.xml")));
    volumes.chain(statuses).collect()
}

fn zone_pages() -> Vec<Answer> {
    answers(&zone_bodies())
}

/// The authored zone pages with `from` replaced by `to` on page `at`.
fn zone_page(at: usize, from: &str, to: &str) -> Vec<Answer> {
    edited(&zone_bodies(), at, from, to)
}

/// The view of the authored zone pages, which a test compares a read
/// against.
fn authored() -> Vec<ListedVolume> {
    zone(zone_pages(), 3).0.unwrap()
}

/// A volume row in the authored shape: its ID, state, and one attached
/// record for each of `instances`, in order.
fn volume_row(id: &str, state: &str, instances: &[&str]) -> String {
    let records: String = instances
        .iter()
        .map(|instance| {
            format!(
                "<item><volumeId>{id}</volumeId><instanceId>{instance}</instanceId><status>attached</status></item>"
            )
        })
        .collect();
    format!(
        "<item><volumeId>{id}</volumeId><size>500</size><availabilityZone>us-east-1a</availabilityZone><status>{state}</status><attachmentSet>{records}</attachmentSet></item>"
    )
}

/// The authored zone pages with `row` placed first on the third volume
/// page.
fn with_third_page_row(row: &str) -> Vec<Answer> {
    let mut bodies = zone_bodies();
    bodies[2] = prepended(&bodies[2], "volumeSet", row);
    answers(&bodies)
}

/// A zone read of the zone named `name` with at most `pages` pages.
fn zone_in(
    name: &str,
    answers: Vec<Answer>,
    pages: u16,
) -> (Result<Vec<ListedVolume>, Unlisted>, Replay) {
    let replay = Replay::new(answers);
    let client = client(replay.clone(), "fake", DEADLINE);
    let mut volumes = Volumes::new(client)
        .unwrap()
        .for_zone(listing_named(name, pages))
        .unwrap();
    (volumes.volumes(ZONE), replay)
}

fn listed(
    volume: &str,
    state: ListedVolumeState,
    status: VolumeStatus,
    attachments: &[&str],
) -> ListedVolume {
    ListedVolume {
        volume: VolumeId::new(volume).unwrap(),
        condition: VolumeCondition { state, status },
        attachments: attachments.iter().map(|id| (*id).to_owned()).collect(),
        units: GIB_500,
        layout: None,
    }
}

/// The units of the 500 GiB every authored volume row states: 500 GiB in
/// 4 KiB units.
const GIB_500: u64 = 500 << 18;

fn zone(answers: Vec<Answer>, pages: u16) -> (Result<Vec<ListedVolume>, Unlisted>, Replay) {
    let replay = Replay::new(answers);
    let mut volumes = zoned(client(replay.clone(), "fake", DEADLINE), pages);
    (volumes.volumes(ZONE), replay)
}

/// Three authored `DescribeVolumes` pages and two `DescribeVolumeStatus`
/// pages, each following the previous page's token, give one view in
/// volume-listing order with every state, status and attachment record as
/// reported. The volume the status listing leaves out reads
/// `insufficient-data`, and the status of a volume the volume listing
/// leaves out is dropped. Each page is one request with the zone filter,
/// and all five share the read's one deadline.
#[test]
fn a_zone_listing_joins_every_volume_page_with_its_status_as_reported() {
    use ListedVolumeState::{Available, Creating, Error, InUse};
    use VolumeStatus::{Impaired, InsufficientData, Ok, Warning};
    let start = Instant::now();
    let (view, replay) = zone(zone_pages(), 3);
    let end = Instant::now();
    assert_eq!(
        view.unwrap(),
        [
            listed("vol-00000000000000a01", InUse, Ok, &["i-0000000000000a001"]),
            listed("vol-00000000000000a02", Available, Warning, &[]),
            listed(
                "vol-00000000000000a03",
                Error,
                Impaired,
                &["i-0000000000000a003", "i-0000000000000a004"]
            ),
            listed(
                "vol-00000000000000a04",
                InUse,
                InsufficientData,
                &["i-0000000000000a005"]
            ),
            listed("vol-00000000000000a05", Creating, InsufficientData, &[]),
            listed("vol-00000000000000a06", InUse, Ok, &["i-0000000000000a006"]),
        ]
    );
    let sent = replay.sent();
    assert_eq!(
        replay.actions(),
        [
            "DescribeVolumes",
            "DescribeVolumes",
            "DescribeVolumes",
            "DescribeVolumeStatus",
            "DescribeVolumeStatus"
        ]
    );
    assert_paged(
        &sent[..3],
        "DescribeVolumes",
        "us-east-1a",
        "",
        "100",
        &[
            None,
            Some("eyJ2IjoyLCJjIjoiYTAyIn0%2B%2F%3D"),
            Some("eyJ2IjoyLCJjIjoiYTA0In0%2B%2F%3D"),
        ],
    );
    assert_paged(
        &sent[3..],
        "DescribeVolumeStatus",
        "us-east-1a",
        "",
        "1000",
        &[None, Some("c3RhdHVzLTI%3D")],
    );
    let deadline = sent[0].deadline;
    assert!(sent.iter().all(|request| request.deadline == deadline));
    assert!(start + DEADLINE <= deadline && deadline <= end + DEADLINE);
}

/// A status text outside the words the adapter knows reads as no value and
/// takes no row away: the authored pages with one volume's status turned to
/// such a text list every other row as reported and that volume with
/// `insufficient-data`. The volume is in turn the one that reads `ok`,
/// `warning` and `impaired`. The texts are a word of no meaning to the
/// adapter and the known word in upper case, with a capital letter, with a
/// space ahead of it or behind it and with a line end behind it.
///
/// The adapter reads such a row and does not drop it, which a listing of the
/// one row cannot show, since a volume with no status row reads
/// `insufficient-data` as well. A volume that the authored status pages
/// leave out lists with the known word of one added row, and with a second
/// added row of such a text, ahead of the first or behind it, the zone is
/// unlisted.
#[test]
fn a_status_outside_the_known_words_reads_insufficient_data_beside_every_other_row() {
    use VolumeStatus::{Impaired, InsufficientData as Unvalued, Ok as Passed, Warning};
    for (word, statuses) in [
        (
            "ok",
            [Unvalued, Warning, Impaired, Unvalued, Unvalued, Passed],
        ),
        (
            "warning",
            [Passed, Unvalued, Impaired, Unvalued, Unvalued, Passed],
        ),
        (
            "impaired",
            [Passed, Warning, Unvalued, Unvalued, Unvalued, Passed],
        ),
    ] {
        let mut expected = authored();
        for (row, status) in expected.iter_mut().zip(statuses) {
            row.condition.status = status;
        }
        let from = format!("<status>{word}<");
        for text in [
            "throttled".to_owned(),
            word.to_uppercase(),
            word[..1].to_uppercase() + &word[1..],
            format!(" {word}"),
            format!("{word} "),
            format!("{word}\n"),
        ] {
            let to = format!("<status>{text}<");
            let (view, replay) = zone(zone_page(3, &from, &to), 3);
            assert_eq!(view.as_ref(), Ok(&expected), "{text:?}");
            assert_eq!(replay.sent().len(), 5, "{text:?}");
        }
    }
    let added = |texts: &[&str]| {
        let row = |text: &&str| status_row("vol-00000000000000a05", text);
        let mut bodies = zone_bodies();
        let rows: String = texts.iter().map(row).collect();
        bodies[4] = prepended(&bodies[4], "volumeStatusSet", &rows);
        let view = zone(answers(&bodies), 3).0;
        view.map(|view| view[4].condition.status)
    };
    assert_eq!(added(&["warning"]), Ok(Warning), "the control row");
    for texts in [["throttled", "warning"], ["warning", "throttled"]] {
        assert_eq!(added(&texts), Err(Unlisted), "{texts:?}");
    }
}

/// A fault on any of the five pages leaves the whole zone unlisted, with no
/// partial view, and the read sends no page after the faulted one.
#[test]
fn a_fault_on_any_page_leaves_the_zone_unlisted() {
    let bodies = zone_bodies();
    let mut ran = 0;
    for (at, body) in bodies.iter().enumerate() {
        for (name, fault) in adverse(body) {
            let mut script = answers(&bodies[..at]);
            script.push(fault);
            let (view, replay) = zone(script, 3);
            assert_eq!(view, Err(Unlisted), "{name} on page {at}");
            assert_eq!(replay.sent().len(), at + 1, "{name} on page {at}");
            ran += 1;
        }
    }
    assert_eq!(ran, 40);
}

/// A first page of any status but 200 leaves the zone unlisted whatever
/// its body, a volume listing included, and so does a call lost in any
/// way. Each read sends one request, so no status and no kind of loss is
/// sent again or read as an empty page.
#[test]
fn every_other_status_and_every_lost_call_leaves_the_zone_unlisted() {
    let (names, answers): (Vec<String>, Vec<Answer>) =
        unusable(&fixture("describe-volumes-zone-3.xml"))
            .into_iter()
            .unzip();
    let replay = Replay::new(answers);
    let mut volumes = zoned(client(replay.clone(), "fake", DEADLINE), 3);
    for (at, name) in names.iter().enumerate() {
        assert_eq!(volumes.volumes(ZONE), Err(Unlisted), "{name}");
        assert_eq!(replay.count(), at + 1, "{name}");
    }
}

/// A page set past the bound and a token that repeats one the read already
/// followed each leave the zone unlisted without sending the page they name.
#[test]
fn a_page_set_past_the_bound_or_a_repeated_token_is_unlisted() {
    let (view, replay) = zone(zone_pages(), 2);
    assert_eq!(view, Err(Unlisted));
    assert_eq!(replay.sent().len(), 2);
    let mut answers = zone_pages();
    let second = fixture("describe-volumes-zone-2.xml")
        .replace("eyJ2IjoyLCJjIjoiYTA0In0+/=", "eyJ2IjoyLCJjIjoiYTAyIn0+/=");
    answers[1] = ok(&second);
    let (view, replay) = zone(answers, 3);
    assert_eq!(view, Err(Unlisted));
    assert_eq!(replay.sent().len(), 2);
    let mut answers = zone_pages();
    let third = fixture("describe-volumes-zone-3.xml").replace(
        "</volumeSet>",
        "</volumeSet>\n    <nextToken>eyJ2IjoyLCJjIjoiYTAyIn0+/=</nextToken>",
    );
    answers[2] = ok(&third);
    let (view, replay) = zone(answers, 4);
    assert_eq!(view, Err(Unlisted));
    assert_eq!(replay.sent().len(), 3);
}

/// The page bound applies to each describe action of a read: a status
/// listing one page past the bound leaves the zone unlisted although the
/// volume listing fits, and the read sends no status page past the bound.
/// The same replies list under a bound of two.
#[test]
fn a_status_listing_past_the_bound_is_unlisted() {
    use ListedVolumeState::{Creating, InUse};
    use VolumeStatus::{InsufficientData, Ok};
    let bodies = zone_bodies();
    let (view, replay) = zone(answers(&bodies[2..]), 1);
    assert_eq!(view, Err(Unlisted));
    assert_eq!(
        replay.actions(),
        ["DescribeVolumes", "DescribeVolumeStatus"]
    );
    let (view, replay) = zone(answers(&bodies[2..]), 2);
    assert_eq!(
        view.unwrap(),
        [
            listed("vol-00000000000000a05", Creating, InsufficientData, &[]),
            listed("vol-00000000000000a06", InUse, Ok, &["i-0000000000000a006"]),
        ]
    );
    assert_eq!(replay.sent().len(), 3);
}

/// A continuation token goes into the next request as the reply holds it,
/// percent-encoded once and whole, a token of 4,000 characters included,
/// and tokens that differ only in letter case or in surrounding whitespace
/// are distinct tokens, so a read that meets them follows each once.
#[test]
fn tokens_that_differ_in_case_or_padding_are_followed_as_written() {
    let page = |token: &str| {
        ok(&format!(
            "<DescribeVolumesResponse><requestId>r</requestId><volumeSet/><nextToken>{token}</nextToken></DescribeVolumesResponse>"
        ))
    };
    let long = "T0ken".repeat(800);
    let mut script = vec![
        page("Tok"),
        page("tok"),
        page(" tok"),
        page("tok\n"),
        page("100%25"),
        page(&long),
    ];
    script.extend(zone_pages());
    let (view, replay) = zone(script, 9);
    assert_eq!(view, Result::Ok(authored()));
    assert_paged(
        &replay.sent()[..9],
        "DescribeVolumes",
        "us-east-1a",
        "",
        "100",
        &[
            None,
            Some("Tok"),
            Some("tok"),
            Some("%20tok"),
            Some("tok%0A"),
            Some("100%2525"),
            Some(&long),
            Some("eyJ2IjoyLCJjIjoiYTAyIn0%2B%2F%3D"),
            Some("eyJ2IjoyLCJjIjoiYTA0In0%2B%2F%3D"),
        ],
    );
}

/// The authored zone pages with the zone field of every volume row and
/// status row replaced by `field`.
fn zone_bodies_naming(field: &str) -> Vec<String> {
    naming(&zone_bodies(), field)
}

/// The authored zone pages with the first row of page `at` renamed to
/// another zone, the one such row of the reply.
fn one_row_of_another_zone(at: usize) -> Vec<String> {
    one_renamed(zone_bodies(), at, false)
}

/// A row with no zone field lists: the authored pages list the same view
/// when no volume row and no status row holds the field. Each request is
/// filtered by the zone's name, and an omitted field shows nothing against
/// the filter.
#[test]
fn a_row_with_no_zone_field_lists() {
    let bodies = zone_bodies_naming("");
    assert_eq!(zone(answers(&bodies), 3).0, Ok(authored()));
}

/// A reply whose rows name another zone is no listing of the zone: the
/// authored pages with every volume row and status row renamed to another
/// zone leave the zone unlisted at the first row, so the read sends one
/// request and the adapter holds the first volume row as the refused one.
#[test]
fn a_reply_whose_rows_name_another_zone_is_unlisted() {
    let bodies = zone_bodies_naming(OTHER);
    let (view, replay) = zone(answers(&bodies), 3);
    assert_eq!(view, Err(Unlisted));
    assert_eq!(replay.sent().len(), 1);
    let first = Refusal::Row {
        action: "DescribeVolumes",
        item: 1,
        id: Some("vol-00000000000000a01".to_owned()),
    };
    assert_eq!(refused(answers(&bodies), 3), Some(first));
}

/// Another zone's rows where the zone's own should stand give no listing,
/// so the zone loop takes no absence of a volume from them: it reads a
/// whole listing with no row of a volume as that volume's attachment
/// absent (`zone_loop::plan`). The authored pages without the volume row
/// and the status row of one in-use volume, which stands for a volume a
/// record of the zone names, list a whole view without that volume under
/// the zone's own name, and leave the zone unlisted once every row names
/// another zone.
#[test]
fn another_zone_s_rows_without_a_recorded_volume_are_no_listing() {
    let recorded = "vol-00000000000000a06";
    let mut bodies = zone_bodies();
    for at in [2, 4] {
        bodies[at] = without_row(&bodies[at], "volumeId", recorded);
    }
    assert!(bodies.iter().all(|body| !body.contains(recorded)));
    let rest: Vec<ListedVolume> = (authored().into_iter())
        .filter(|row| row.volume.as_str() != recorded)
        .collect();
    assert_eq!(rest.len(), 5);
    let own = zone(answers(&bodies), 3).0;
    assert_eq!(own, Ok(rest), "under the zone's own name");
    let renamed: Vec<String> = (bodies.iter())
        .map(|body| body.replace(NAMED, OTHER))
        .collect();
    let (view, replay) = zone(answers(&renamed), 3);
    assert_eq!(view, Err(Unlisted), "a whole view without {recorded}");
    assert_eq!(replay.sent().len(), 1);
}

/// One row of another zone among the zone's own rows leaves the zone
/// unlisted, and the read sends no page after the one that holds the row.
/// The adapter holds the row by its place in reply order: it opens the
/// second volume page, behind the two rows of the first. The held refusal
/// prints as the line of a refused row, which names the action, the place
/// and the ID the row holds.
#[test]
fn a_row_of_another_zone_among_the_zone_s_own_leaves_the_zone_unlisted() {
    let bodies = one_row_of_another_zone(1);
    let (view, replay) = zone(answers(&bodies), 3);
    assert_eq!(view, Err(Unlisted));
    assert_eq!(replay.sent().len(), 2);
    let third = Refusal::Row {
        action: "DescribeVolumes",
        item: 3,
        id: Some("vol-00000000000000a03".to_owned()),
    };
    assert_eq!(
        third.to_string(),
        "item 3 of DescribeVolumes is a row the listing cannot read, or one that differs from an \
         earlier row of its volume or instance; the row holds the ID vol-00000000000000a03"
    );
    assert_eq!(refused(answers(&bodies), 3), Some(third));
}

/// One status row of another zone leaves the zone unlisted behind a volume
/// listing of the zone's own rows, whether or not the volume listing holds
/// the row's volume: the first row of the first status page names a listed
/// volume, and the last row of the second, the sixth status row, names one
/// the volume listing leaves out. The adapter holds each by its place among
/// the status rows.
#[test]
fn a_status_row_of_another_zone_leaves_the_zone_unlisted() {
    let status = |item, id: &str| Refusal::Row {
        action: "DescribeVolumeStatus",
        item,
        id: Some(id.to_owned()),
    };
    let bodies = one_row_of_another_zone(3);
    let (view, replay) = zone(answers(&bodies), 3);
    assert_eq!(view, Err(Unlisted), "a listed volume's status");
    assert_eq!(replay.sent().len(), 4);
    let first = status(1, "vol-00000000000000a01");
    assert_eq!(refused(answers(&bodies), 3), Some(first));
    let dropped = "<volumeId>vol-00000000000000a99</volumeId>\n            ";
    let from = format!("{dropped}{NAMED}");
    let to = format!("{dropped}{OTHER}");
    let (view, replay) = zone(zone_page(4, &from, &to), 3);
    assert_eq!(view, Err(Unlisted), "an unlisted volume's status");
    assert_eq!(replay.sent().len(), 5);
    let sixth = status(6, "vol-00000000000000a99");
    assert_eq!(refused(zone_page(4, &from, &to), 3), Some(sixth));
}

/// A zone field lists only where its text is exactly the listing's name.
/// A field that reads the name padded or in upper case, an empty field, a
/// field that holds an element beside the name, and a second field of
/// another zone beside one of the zone's own, in either order, each leave
/// the zone unlisted, in a volume row and in a status row, and the read
/// sends no page after the refused one.
#[test]
fn a_zone_field_that_reads_other_than_the_listing_s_name_leaves_the_zone_unlisted() {
    for form in misnamed() {
        for at in [0, 3] {
            let (view, replay) = zone(zone_page(at, NAMED, &form), 3);
            assert_eq!(view, Err(Unlisted), "{form} on page {at}");
            assert_eq!(replay.sent().len(), at + 1, "{form} on page {at}");
        }
    }
}

/// A read takes a row by the elements it names: the authored pages list
/// the same view when every volume row, attachment record, status row and
/// status detail also holds elements the adapter never reads, among them
/// an `availabilityZoneId`, whose name the zone field's begins and whose
/// text is no zone name.
#[test]
fn a_row_with_an_extra_element_lists_the_same() {
    let extra = "<item><futureField><nested>x</nested></futureField><availabilityZoneId>use1-az2</availabilityZoneId>";
    let event =
        "<item><eventId>e</eventId><eventType>potential-data-inconsistency</eventType></item>";
    let bodies: Vec<String> = zone_bodies()
        .iter()
        .map(|body| {
            body.replace("<eventsSet/>", &format!("<eventsSet>{event}</eventsSet>"))
                .replace(
                    "<actionsSet/>",
                    &format!("<actionsSet>{event}</actionsSet>"),
                )
                .replace("<item>", extra)
        })
        .collect();
    assert!(bodies.iter().all(|body| body.contains(extra)));
    assert!(bodies[3].contains("<eventsSet><item>") && bodies[3].contains("<actionsSet><item>"));
    assert_eq!(zone(answers(&bodies), 3).0, Ok(authored()));
}

/// An unusable answer on any later page leaves the zone unlisted too:
/// after each prefix of whole pages of either action, every status but
/// 200 and every lost call is unlisted, and the read sends no page after
/// it, so no status and no kind of loss ends a listing early.
#[test]
fn every_other_status_and_every_lost_call_on_a_later_page_leaves_the_zone_unlisted() {
    let page = |action: &str, set: &str, token: &str| {
        format!("<{action}Response><{set}/><nextToken>{token}</nextToken></{action}Response>")
    };
    let pages = [
        page("DescribeVolumes", "volumeSet", "v1"),
        page("DescribeVolumes", "volumeSet", "v2"),
        page("DescribeVolumes", "volumeSet", ""),
        page("DescribeVolumeStatus", "volumeStatusSet", "s1"),
        page("DescribeVolumeStatus", "volumeStatusSet", ""),
    ];
    let (whole, replay) = zone(answers(&pages), 3);
    assert_eq!(whole, Ok(Vec::new()));
    assert_eq!(replay.count(), 5);
    for at in 1..pages.len() {
        let (names, unusable): (Vec<String>, Vec<Answer>) =
            unusable(&pages[at]).into_iter().unzip();
        let script = unusable
            .into_iter()
            .flat_map(|answer| answers(&pages[..at]).into_iter().chain([answer]));
        let replay = Replay::new(script);
        let mut volumes = zoned(client(replay.clone(), "fake", DEADLINE), 3);
        for (read, name) in names.iter().enumerate() {
            assert_eq!(volumes.volumes(ZONE), Err(Unlisted), "{name} on page {at}");
            assert_eq!(replay.count(), (read + 1) * (at + 1), "{name} on page {at}");
        }
    }
}

/// A view holds every volume of a listing longer than a page: 600 volumes
/// on six pages of 100, with their statuses on one page, list as 600 rows
/// in reply order.
#[test]
fn a_listing_of_six_hundred_volumes_lists_every_volume() {
    use ListedVolumeState::InUse;
    use VolumeStatus::Impaired;
    let ids: Vec<String> = (1..=600).map(|at| format!("vol-{at:017x}")).collect();
    let mut script: Vec<Answer> = ids
        .chunks(100)
        .enumerate()
        .map(|(page, ids)| {
            let rows: String = ids.iter().map(|id| volume_row(id, "in-use", &[])).collect();
            let token = match page {
                5 => String::new(),
                _ => format!("<nextToken>page-{page}</nextToken>"),
            };
            ok(&format!(
                "<DescribeVolumesResponse><volumeSet>{rows}</volumeSet>{token}</DescribeVolumesResponse>"
            ))
        })
        .collect();
    let statuses: String = ids.iter().map(|id| status_row(id, "impaired")).collect();
    script.push(ok(&format!(
        "<DescribeVolumeStatusResponse><volumeStatusSet>{statuses}</volumeStatusSet></DescribeVolumeStatusResponse>"
    )));
    let expected: Vec<ListedVolume> = ids
        .iter()
        .map(|id| listed(id, InUse, Impaired, &[]))
        .collect();
    let (view, replay) = zone(script, 6);
    assert_eq!(view, Ok(expected));
    assert_eq!(replay.sent().len(), 7);
}

/// An adapter reads the zone its listing is configured for, by number: one
/// configured for zone 7 lists zone 7 and refuses zone 1 before any
/// request. Its replies hold rows of the zone it is named for.
#[test]
fn an_adapter_reads_the_zone_number_it_is_configured_for() {
    let bodies = zone_bodies_naming("<availabilityZone>us-east-1c</availabilityZone>");
    let replay = Replay::new(answers(&bodies[2..]));
    let mut volumes = Volumes::new(client(replay.clone(), "fake", DEADLINE))
        .unwrap()
        .for_zone(listing_of(Zone(7), "us-east-1c", 2))
        .unwrap();
    assert_eq!(volumes.volumes(ZONE), Err(Unlisted));
    assert_eq!(replay.count(), 0);
    assert_eq!(volumes.volumes(Zone(7)).map(|view| view.len()), Ok(2));
    assert_paged(
        &replay.sent()[..1],
        "DescribeVolumes",
        "us-east-1c",
        "",
        "100",
        &[None],
    );
}

/// The read follows tokens per describe action: a status listing whose
/// token equals one the volume listing carried lists, and each request
/// carries the token of its own action's previous page.
#[test]
fn a_status_listing_may_carry_a_token_of_the_volume_listing() {
    let page = |action: &str, set: &str, token: &str| {
        ok(&format!(
            "<{action}Response><{set}/><nextToken>{token}</nextToken></{action}Response>"
        ))
    };
    let script = vec![
        page("DescribeVolumes", "volumeSet", "same"),
        page("DescribeVolumes", "volumeSet", ""),
        page("DescribeVolumeStatus", "volumeStatusSet", "same"),
        page("DescribeVolumeStatus", "volumeStatusSet", ""),
    ];
    let (view, replay) = zone(script, 2);
    assert_eq!(view, Ok(Vec::new()));
    let sent = replay.sent();
    let tokens = [None, Some("same")];
    assert_paged(
        &sent[..2],
        "DescribeVolumes",
        "us-east-1a",
        "",
        "100",
        &tokens,
    );
    assert_paged(
        &sent[2..],
        "DescribeVolumeStatus",
        "us-east-1a",
        "",
        "1000",
        &tokens,
    );
}

/// In every state and with every status, a row that lacks an element the
/// read takes, or holds it empty, leaves the zone unlisted: no state
/// stands in for a missing volume ID, state, attachment set or status.
/// Each row lists before the element is taken out.
#[test]
fn a_row_without_an_element_it_needs_is_unlisted_in_every_state() {
    let id = "vol-00000000000000b01";
    let volumes = |rows: &str| {
        ok(&format!(
            "<DescribeVolumesResponse><volumeSet>{rows}</volumeSet></DescribeVolumesResponse>"
        ))
    };
    let statuses = |rows: &str| {
        ok(&format!(
            "<DescribeVolumeStatusResponse><volumeStatusSet>{rows}</volumeStatusSet></DescribeVolumeStatusResponse>"
        ))
    };
    let mut ran = 0;
    for state in [
        "creating",
        "available",
        "in-use",
        "deleting",
        "deleted",
        "error",
    ] {
        let row = volume_row(id, state, &["i-0000000000000b001"]);
        let whole = zone(vec![volumes(&row), statuses("")], 1).0;
        assert_eq!(whole.map(|view| view.len()), Ok(1), "{state}");
        let records = "<attachmentSet>";
        let (before, after) = row.split_once(records).unwrap();
        let (_, after) = after.split_once("</attachmentSet>").unwrap();
        let named = format!("<volumeId>{id}</volumeId>");
        let stated = format!("<status>{state}</status>");
        for broken in [
            row.replacen(&named, "", 1),
            row.replacen(&named, "<volumeId/>", 1),
            row.replacen(&stated, "", 1),
            row.replacen(&stated, "<status/>", 1),
            format!("{before}{after}"),
        ] {
            assert_ne!(broken, row);
            let (view, replay) = zone(vec![volumes(&broken)], 1);
            assert_eq!(view, Err(Unlisted), "{state}: {broken}");
            assert_eq!(replay.count(), 1);
            ran += 1;
        }
    }
    let volume = volume_row(id, "in-use", &[]);
    for status in ["ok", "warning", "impaired", "insufficient-data"] {
        let row = status_row(id, status);
        let whole = zone(vec![volumes(&volume), statuses(&row)], 1).0;
        assert_eq!(whole.map(|view| view.len()), Ok(1), "{status}");
        let named = format!("<volumeId>{id}</volumeId>");
        let summary = format!("<volumeStatus><status>{status}</status>");
        let (before, after) = row.split_once("<volumeStatus>").unwrap();
        let (_, after) = after.split_once("</volumeStatus>").unwrap();
        for broken in [
            row.replacen(&named, "", 1),
            row.replacen(&named, "<volumeId/>", 1),
            row.replacen(&summary, "<volumeStatus>", 1),
            row.replacen(&summary, "<volumeStatus><status/>", 1),
            format!("{before}{after}"),
        ] {
            assert_ne!(broken, row);
            let (view, replay) = zone(vec![volumes(&volume), statuses(&broken)], 1);
            assert_eq!(view, Err(Unlisted), "{status}: {broken}");
            assert_eq!(replay.count(), 2);
            ran += 1;
        }
    }
    assert_eq!(ran, 6 * 5 + 4 * 5);
}

/// A status row in the authored shape: its volume ID and summary status,
/// with a failed detail under every summary, so a view shows that it
/// takes the summary.
fn status_row(id: &str, status: &str) -> String {
    format!(
        "<item><volumeId>{id}</volumeId><availabilityZone>us-east-1a</availabilityZone><volumeStatus><status>{status}</status><details><item><name>io-enabled</name><status>failed</status></item></details></volumeStatus></item>"
    )
}

/// Each read of one adapter lists only its own replies, under its own
/// deadline. After a read of the authored pages, a read whose replies
/// drop four volumes, change the state and the attachment of one, and
/// leave it out of the status listing lists exactly those replies. A read
/// that fails after it is unlisted, and the read after that lists the
/// authored pages again.
#[test]
fn each_zone_read_lists_its_own_replies_and_a_failed_read_is_unlisted() {
    use ListedVolumeState::{Error, InUse};
    use VolumeStatus::{InsufficientData, Ok};
    let volumes = format!(
        "<DescribeVolumesResponse><requestId>r</requestId><volumeSet>{}{}</volumeSet></DescribeVolumesResponse>",
        volume_row("vol-00000000000000a01", "error", &["i-0000000000000b001"]),
        volume_row("vol-00000000000000a03", "in-use", &[])
    );
    let statuses = format!(
        "<DescribeVolumeStatusResponse><requestId>r</requestId><volumeStatusSet>{}</volumeStatusSet></DescribeVolumeStatusResponse>",
        status_row("vol-00000000000000a03", "ok")
    );
    let mut script = zone_pages();
    script.extend([ok(&volumes), ok(&statuses), ok(&volumes)]);
    script.push(Answer::Reply(503, fixture("request-limit-exceeded.xml")));
    script.extend(zone_pages());
    let replay = Replay::new(script);
    let mut adapter = zoned(client(replay.clone(), "fake", DEADLINE), 3);
    let changed = vec![
        listed(
            "vol-00000000000000a01",
            Error,
            InsufficientData,
            &["i-0000000000000b001"],
        ),
        listed("vol-00000000000000a03", InUse, Ok, &[]),
    ];
    let mut starts = vec![Instant::now()];
    assert_eq!(adapter.volumes(ZONE), Result::Ok(authored()));
    starts.push(Instant::now());
    assert_eq!(adapter.volumes(ZONE), Result::Ok(changed));
    starts.push(Instant::now());
    assert_eq!(adapter.volumes(ZONE), Err(Unlisted));
    starts.push(Instant::now());
    assert_eq!(adapter.volumes(ZONE), Result::Ok(authored()));
    let end = Instant::now();
    let sent = replay.sent();
    let reads = [&sent[..5], &sent[5..7], &sent[7..9], &sent[9..]];
    assert_eq!(reads[3].len(), 5);
    for (read, start) in reads.iter().zip(&starts) {
        let deadline = read[0].deadline;
        assert!(read.iter().all(|request| request.deadline == deadline));
        assert!(*start + DEADLINE <= deadline && deadline <= end + DEADLINE);
    }
}

/// A volume ID `VolumeId` refuses, an undocumented state, a volume without
/// its state or attachment set, a status item without its status or with a
/// blank one, two differing statuses or two differing rows for one volume,
/// a page without its set, a set holding text and a token holding an
/// element each leave the zone unlisted, and the read sends no page after
/// the refused one. A zone other than the configured one is unlisted before
/// any request.
#[test]
fn an_unreadable_value_leaves_the_zone_unlisted() {
    let cases = [
        (
            "volume ID",
            1,
            "vol-00000000000000a03",
            "vol-0000000000000000a03",
        ),
        ("state", 2, "<status>creating", "<status>optimizing"),
        (
            "no state",
            0,
            "<status>in-use</status>",
            "<state>in-use</state>",
        ),
        ("no attachment set", 0, "<attachmentSet/>", "<attachments/>"),
        ("blank status", 3, "<status>warning<", "<status> \n<"),
        ("no volume status", 3, "volumeStatus>", "volumeHealth>"),
        ("status volume ID", 4, "vol-00000000000000a99", "volume-a99"),
        (
            "two statuses",
            4,
            "vol-00000000000000a99",
            "vol-00000000000000a02",
        ),
        (
            "two rows",
            2,
            "vol-00000000000000a05",
            "vol-00000000000000a02",
        ),
        (
            "differing attachments across pages",
            2,
            "vol-00000000000000a06",
            "vol-00000000000000a04",
        ),
        ("volume set", 0, "volumeSet>", "volumes>"),
        ("status set", 3, "volumeStatusSet>", "statuses>"),
        ("padded state", 0, "<status>available", "<status> available"),
        (
            "state in upper case",
            2,
            "<status>creating",
            "<status>CREATING",
        ),
        (
            "padded volume ID",
            1,
            "<volumeId>vol-00000000000000a03<",
            "<volumeId> vol-00000000000000a03<",
        ),
        (
            "volume ID in upper case",
            2,
            "vol-00000000000000a05",
            "VOL-00000000000000A05",
        ),
        (
            "padded status volume ID",
            4,
            "vol-00000000000000a99<",
            "vol-00000000000000a99\n<",
        ),
        (
            "status volume ID in upper case",
            3,
            "vol-00000000000000a02",
            "VOL-00000000000000A02",
        ),
        (
            "volume set in another letter case",
            0,
            "volumeSet>",
            "VolumeSet>",
        ),
        (
            "volume status in another letter case",
            3,
            "volumeStatus>",
            "VolumeStatus>",
        ),
        ("text in a set", 1, "<volumeSet>", "<volumeSet>text"),
        (
            "nested token",
            1,
            "<nextToken>eyJ2IjoyLCJjIjoiYTA0In0+/=</nextToken>",
            "<nextToken><token>eyJ2IjoyLCJjIjoiYTA0In0+/=</token></nextToken>",
        ),
    ];
    for (name, at, from, to) in cases {
        let (view, replay) = zone(zone_page(at, from, to), 3);
        assert_eq!(view, Err(Unlisted), "{name}");
        assert_eq!(replay.sent().len(), at + 1, "{name}");
    }
    let replay = Replay::new([]);
    let mut volumes = zoned(client(replay.clone(), "fake", DEADLINE), 3);
    assert_eq!(volumes.volumes(Zone(2)), Err(Unlisted));
    assert_eq!(volumes.volumes(Zone(0)), Err(Unlisted));
    assert!(replay.sent().is_empty());
}

/// Volumes in states `deleting` and `deleted` list with those states.
#[test]
fn deleting_and_deleted_volumes_list_with_their_states() {
    let mut answers = zone_page(0, "<status>available", "<status>deleting");
    answers[2] = zone_page(2, "<status>creating", "<status>deleted").remove(2);
    let view = zone(answers, 3).0.unwrap();
    let states: Vec<ListedVolumeState> = view.iter().map(|volume| volume.condition.state).collect();
    use ListedVolumeState::{Deleted, Deleting, Error, InUse};
    assert_eq!(states, [InUse, Deleting, Error, InUse, Deleted, InUse]);
}

/// Under each scripted fault of the client tests, a zone listing is unlisted
/// after one request, and a fault on the second page after one complete
/// page leaves it unlisted after two.
#[test]
fn every_scripted_fault_leaves_the_zone_unlisted_with_one_request_per_page() {
    let deadline = Duration::from_millis(500);
    assert_each_fault_unlisted(deadline, |client| zoned(client, 3).volumes(ZONE));
    let first = fixture("describe-volumes-zone-1.xml");
    let count = AtomicUsize::new(0);
    let server = serve(move |_| match count.fetch_add(1, Ordering::SeqCst) {
        0 => LoopbackAnswer::Reply(reply("200 OK", first.as_bytes())),
        _ => LoopbackAnswer::Reset(Vec::new()),
    });
    let mut volumes = zoned(client(Https::plain(), &server.host(), deadline), 3);
    assert_eq!(volumes.volumes(ZONE), Err(Unlisted));
    thread::sleep(Duration::from_millis(100));
    assert_eq!(server.served.requests(), 2);
}

/// The control for the paged one-attempt check: under the planted re-send
/// wire, a zone listing makes the server read two requests for one page.
#[test]
fn a_wire_that_sends_again_fails_the_one_attempt_check_under_a_zone_listing() {
    let twice = reset();
    let mut volumes = zoned(client(Resend(Https::plain()), &twice.host, DEADLINE), 3);
    assert_eq!(volumes.volumes(ZONE), Err(Unlisted));
    assert_eq!(
        twice.one_attempt(),
        Err("reset after the request: 2 requests, expected 1".to_owned())
    );
}

/// A listing whose first page takes 40 percent of the deadline gives the
/// second page, which stalls on a new connection, only the time left, so
/// the read returns within the wire's slack of its one deadline.
#[test]
fn the_pages_of_one_listing_share_its_deadline() {
    let deadline = Duration::from_secs(1);
    let first = fixture("describe-volumes-zone-1.xml");
    let count = AtomicUsize::new(0);
    let server = serve(move |_| match count.fetch_add(1, Ordering::SeqCst) {
        0 => {
            thread::sleep(deadline * 4 / 10);
            LoopbackAnswer::Reply(reply("200 OK", first.as_bytes()))
        }
        _ => silent(deadline * 2),
    });
    let mut volumes = zoned(client(Https::plain(), &server.host(), deadline), 3);
    let start = Instant::now();
    assert_eq!(volumes.volumes(ZONE), Err(Unlisted));
    let elapsed = start.elapsed();
    assert!(elapsed >= deadline, "{elapsed:?}");
    assert!(
        elapsed < deadline + Duration::from_millis(250),
        "{elapsed:?}"
    );
    assert_eq!(server.served.requests(), 2);
}

/// A read sends nothing once its deadline has passed. A first page that
/// arrives after the deadline is the read's last request: the read sends
/// neither the continuation page its token names nor, when the volume
/// listing ends on that page, the status listing.
#[test]
fn a_read_sends_no_page_after_its_deadline() {
    let deadline = Duration::from_millis(50);
    let bodies = zone_bodies();
    for (name, first) in [("continuation", &bodies[0]), ("status listing", &bodies[2])] {
        let replay = Replay::new([ok(first), ok(&bodies[1]), ok(&bodies[2])]);
        let wire = Delayed {
            inner: replay.clone(),
            delay: deadline + Duration::from_millis(10),
        };
        let mut volumes = zoned(client(wire, "fake", deadline), 3);
        assert_eq!(volumes.volumes(ZONE), Err(Unlisted), "{name}");
        assert_eq!(replay.actions(), ["DescribeVolumes"], "{name}");
    }
}

/// Every volume state lists with every status and with its attachment
/// records as the replies hold them, so no state decides a volume's
/// status or its attachments. For each state, one volume the status
/// listing leaves out reads `insufficient-data`. Half of the volumes have
/// IDs of one or two digits, which `VolumeId` accepts.
#[test]
fn every_state_lists_with_every_status_and_its_attachment_records() {
    use ListedVolumeState::{Available, Creating, Deleted, Deleting, Error, InUse};
    use VolumeStatus::{Impaired, InsufficientData, Ok, Warning};
    let states = [
        ("creating", Creating),
        ("available", Available),
        ("in-use", InUse),
        ("deleting", Deleting),
        ("deleted", Deleted),
        ("error", Error),
    ];
    let statuses = [
        (Some("ok"), Ok),
        (Some("warning"), Warning),
        (Some("impaired"), Impaired),
        (Some("insufficient-data"), InsufficientData),
        (None, InsufficientData),
    ];
    let records = ["i-0000000000000c001", "i-0000000000000c002", ""];
    let (mut rows, mut status_rows, mut expected) = (String::new(), String::new(), Vec::new());
    for (at, (state_text, state)) in states.iter().enumerate() {
        for (with, (status_text, status)) in statuses.iter().enumerate() {
            let number = at * statuses.len() + with + 1;
            let id = match number % 2 {
                0 => format!("vol-{number:017x}"),
                _ => format!("vol-{number:x}"),
            };
            let attachments = &records[..(at + with) % (records.len() + 1)];
            rows.push_str(&volume_row(&id, state_text, attachments));
            if let Some(status_text) = status_text {
                status_rows.push_str(&status_row(&id, status_text));
            }
            expected.push(listed(&id, *state, *status, attachments));
        }
    }
    let script = vec![
        ok(&format!(
            "<DescribeVolumesResponse><requestId>r</requestId><volumeSet>{rows}</volumeSet></DescribeVolumesResponse>"
        )),
        ok(&format!(
            "<DescribeVolumeStatusResponse><requestId>r</requestId><volumeStatusSet>{status_rows}</volumeStatusSet></DescribeVolumeStatusResponse>"
        )),
    ];
    assert_eq!(expected.len(), 30);
    assert_eq!(zone(script, 1).0, Result::Ok(expected));
}

/// Element order inside a reply may vary: a page whose token precedes its
/// set, and status items that hold `volumeId` last, read the same.
#[test]
fn a_reply_in_another_element_order_lists_the_same_view() {
    let (expected, _) = zone(zone_pages(), 3);
    let mut answers = zone_pages();
    let first = fixture("describe-volumes-zone-1.xml");
    let (head, rest) = first.split_once("<volumeSet>").unwrap();
    let (set, tail) = rest.split_once("</volumeSet>").unwrap();
    let (token, end) = tail.split_once("</nextToken>").unwrap();
    let reordered = format!("{head}{token}</nextToken><volumeSet>{set}</volumeSet>{end}");
    answers[0] = ok(&reordered);
    let mut status = fixture("describe-volume-status-zone-2.xml");
    for id in ["a04", "a06", "a99"] {
        let element = format!("<volumeId>vol-00000000000000{id}</volumeId>");
        let (before, after) = status.split_once(&element).unwrap();
        let (item, rest) = after.split_once("<actionsSet/>").unwrap();
        status = format!("{before}{item}<actionsSet/>{element}{rest}");
    }
    answers[4] = ok(&status);
    let (view, _) = zone(answers, 3);
    assert_eq!(view, expected);
    assert!(view.is_ok());
}

/// A page whose set is empty but which carries a token continues the read,
/// so an empty middle page truncates nothing, and the next request carries
/// that token.
#[test]
fn an_empty_page_with_a_token_continues_the_listing() {
    let empty = r#"<DescribeVolumesResponse xmlns="http://ec2.amazonaws.com/doc/2016-11-15/">
    <requestId>1b2c3d4e-0000-4000-8000-0000000000ff</requestId>
    <volumeSet/>
    <nextToken>ZW1wdHk=</nextToken>
</DescribeVolumesResponse>"#;
    let mut script = zone_pages();
    script.insert(1, ok(empty));
    let (view, replay) = zone(script, 4);
    assert_eq!(view, Ok(authored()));
    let sent = replay.sent();
    assert_paged(
        &sent[..4],
        "DescribeVolumes",
        "us-east-1a",
        "",
        "100",
        &[
            None,
            Some("eyJ2IjoyLCJjIjoiYTAyIn0%2B%2F%3D"),
            Some("ZW1wdHk%3D"),
            Some("eyJ2IjoyLCJjIjoiYTA0In0%2B%2F%3D"),
        ],
    );
    assert_paged(
        &sent[4..],
        "DescribeVolumeStatus",
        "us-east-1a",
        "",
        "1000",
        &[None, Some("c3RhdHVzLTI%3D")],
    );
}

/// A status repeated with the same value for one volume lists once. A
/// status text outside the known words has the value of
/// `insufficient-data`, so a row of each, or two rows of two such texts,
/// repeat one value. Ahead of a row that reads `ok` such a text is another
/// value, and the zone is unlisted.
#[test]
fn a_repeated_identical_status_lists_the_volume_once() {
    let script = zone_page(4, "vol-00000000000000a99", "vol-00000000000000a06");
    assert_eq!(zone(script, 3).0, Ok(authored()));
    let ahead = |id: &str, texts: &[&str]| {
        let rows: String = texts.iter().map(|text| status_row(id, text)).collect();
        let mut bodies = zone_bodies();
        bodies[4] = prepended(&bodies[4], "volumeStatusSet", &rows);
        zone(answers(&bodies), 3).0
    };
    let (unvalued, sound) = ("vol-00000000000000a04", "vol-00000000000000a06");
    assert_eq!(ahead(unvalued, &["throttled"]), Ok(authored()));
    assert_eq!(ahead(unvalued, &["throttled", "paused"]), Ok(authored()));
    assert_eq!(ahead(sound, &["ok"]), Ok(authored()));
    assert_eq!(ahead(sound, &["throttled"]), Err(Unlisted));
}

/// A client of a region whose name the zone's name does not extend in the
/// shape of an AWS zone name builds no zone adapter, so a client of another
/// region cannot answer the zone filter with an empty listing. The check
/// reads the names only; it does not show that the account has the zone.
#[test]
fn a_client_outside_the_zones_region_builds_no_zone_adapter() {
    assert_zone_names(|client, listing| Volumes::new(client).unwrap().for_zone(listing).is_some());
}

#[test]
fn a_client_of_another_service_builds_no_adapter() {
    let service = crate::loopback::client(
        Replay::default(),
        "fake".to_owned(),
        crate::loopback::refused(),
        Manual::at(crate::loopback::origin()),
        DEADLINE,
    );
    assert!(Volumes::new(service).is_none());
}

/// A volume row repeated unchanged on a later page lists as reported, so
/// only differing repeats refuse the view.
#[test]
fn an_identical_repeated_volume_row_lists_as_reported() {
    let row = volume_row("vol-00000000000000a01", "in-use", &["i-0000000000000a001"]);
    let view = zone(with_third_page_row(&row), 3).0.unwrap();
    assert_eq!(view.len(), 7);
    assert_eq!(view[4], view[0]);
}

/// A volume row repeated on a later page with the same attachment entries
/// in another order lists as reported; a repeat with the same instances
/// but one entry counted twice leaves the zone unlisted after the page
/// that holds it.
#[test]
fn a_repeated_row_with_its_attachments_reordered_lists_as_reported() {
    let (a03, a04) = ("i-0000000000000a003", "i-0000000000000a004");
    let reordered = volume_row("vol-00000000000000a03", "error", &[a04, a03]);
    let view = zone(with_third_page_row(&reordered), 3).0.unwrap();
    assert_eq!(view.len(), 7);
    assert_eq!(view[4].volume, view[2].volume);
    assert_eq!(view[2].attachments, [a03, a04]);
    assert_eq!(view[4].attachments, [a04, a03]);
    let counted = volume_row("vol-00000000000000a03", "error", &[a03, a03, a04]);
    let (view, replay) = zone(with_third_page_row(&counted), 3);
    assert_eq!(view, Err(Unlisted));
    assert_eq!(replay.sent().len(), 3);
}

/// An empty zone lists as an empty view after one request of each action,
/// and every request names the local zone's name in its filter.
#[test]
fn an_empty_local_zone_lists_an_empty_view() {
    let replay = Replay::new([
        ok(
            "<DescribeVolumesResponse><requestId>r</requestId><volumeSet/></DescribeVolumesResponse>",
        ),
        ok(
            "<DescribeVolumeStatusResponse><requestId>r</requestId><volumeStatusSet/></DescribeVolumeStatusResponse>",
        ),
    ]);
    let client = client(replay.clone(), "fake", DEADLINE);
    let mut volumes = Volumes::new(client)
        .unwrap()
        .for_zone(listing_named("us-east-1-bos-1a", 3))
        .unwrap();
    assert_eq!(volumes.volumes(ZONE), Ok(Vec::new()));
    let sent = replay.sent();
    assert_paged(
        &sent[..1],
        "DescribeVolumes",
        "us-east-1-bos-1a",
        "",
        "100",
        &[None],
    );
    assert_paged(
        &sent[1..],
        "DescribeVolumeStatus",
        "us-east-1-bos-1a",
        "",
        "1000",
        &[None],
    );
}

/// A multi-page listing of a local zone names that zone in the filter of
/// every request of both actions, continuation requests included.
#[test]
fn a_local_zone_listing_names_its_zone_on_every_page() {
    let name = "us-east-1-bos-1a";
    let bodies: Vec<String> = zone_bodies()
        .iter()
        .map(|body| body.replace("us-east-1a<", &format!("{name}<")))
        .collect();
    let (view, replay) = zone_in(name, answers(&bodies), 3);
    assert_eq!(view, Ok(authored()));
    let sent = replay.sent();
    assert_paged(
        &sent[..3],
        "DescribeVolumes",
        name,
        "",
        "100",
        &[
            None,
            Some("eyJ2IjoyLCJjIjoiYTAyIn0%2B%2F%3D"),
            Some("eyJ2IjoyLCJjIjoiYTA0In0%2B%2F%3D"),
        ],
    );
    assert_paged(
        &sent[3..],
        "DescribeVolumeStatus",
        name,
        "",
        "1000",
        &[None, Some("c3RhdHVzLTI%3D")],
    );
}

/// A read after a read that failed on its first status page starts again
/// from the first volume page with no token and lists the healthy view,
/// with nothing kept from the failed read.
#[test]
fn a_read_after_an_unlisted_read_starts_from_the_first_page() {
    let mut script = zone_page(0, "i-0000000000000a001", "i-0000000000000b001");
    script.truncate(3);
    script.push(Answer::Reply(503, fixture("request-limit-exceeded.xml")));
    script.extend(zone_pages());
    let replay = Replay::new(script);
    let mut volumes = zoned(client(replay.clone(), "fake", DEADLINE), 3);
    assert_eq!(volumes.volumes(ZONE), Err(Unlisted));
    assert_eq!(replay.sent().len(), 4);
    assert_eq!(volumes.volumes(ZONE), Ok(authored()));
    let sent = replay.sent();
    assert_paged(
        &sent[4..7],
        "DescribeVolumes",
        "us-east-1a",
        "",
        "100",
        &[
            None,
            Some("eyJ2IjoyLCJjIjoiYTAyIn0%2B%2F%3D"),
            Some("eyJ2IjoyLCJjIjoiYTA0In0%2B%2F%3D"),
        ],
    );
    assert_paged(
        &sent[7..],
        "DescribeVolumeStatus",
        "us-east-1a",
        "",
        "1000",
        &[None, Some("c3RhdHVzLTI%3D")],
    );
}

/// A full page of the size a zone read asks for, whose volumes each carry
/// 50 tags with keys of 128 `k` characters and 256-character values, arrives
/// within the EC2 body cap and lists. The same page with tag text of
/// `&amp;` (the XML encoding of `&`) or of
/// four-byte characters passes the cap, and the read is unlisted after
/// that page.
#[test]
fn a_full_page_of_one_byte_tag_characters_fits_the_body_cap() {
    let per_page: usize = ZONE_VOLUMES.per_page.parse().unwrap();
    let page = |character: &str| {
        let tag = format!(
            "<item><key>{}</key><value>{}</value></item>",
            character.repeat(128),
            character.repeat(256)
        );
        let mut body = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<DescribeVolumesResponse xmlns=\"http://ec2.amazonaws.com/doc/2016-11-15/\"><requestId>r</requestId><volumeSet>",
        );
        for id in 1..=per_page {
            body.push_str(&format!(
                "<item><volumeId>vol-{id:017x}</volumeId><size>500</size><snapshotId/><availabilityZone>us-east-1a</availabilityZone><status>in-use</status><createTime>2026-01-01T00:00:00.000Z</createTime><attachmentSet><item><volumeId>vol-{id:017x}</volumeId><instanceId>i-{id:017x}</instanceId><device>/dev/sdf</device><status>attached</status><attachTime>2026-01-01T00:01:00.000Z</attachTime><deleteOnTermination>false</deleteOnTermination></item></attachmentSet><tagSet>{}</tagSet><volumeType>io2</volumeType><iops>16000</iops><encrypted>true</encrypted><multiAttachEnabled>true</multiAttachEnabled></item>",
                tag.repeat(50)
            ));
        }
        body.push_str("</volumeSet></DescribeVolumesResponse>");
        body
    };
    let read = |body: String| {
        let statuses = "<DescribeVolumeStatusResponse><requestId>r</requestId><volumeStatusSet/></DescribeVolumeStatusResponse>";
        let count = AtomicUsize::new(0);
        let server = serve(move |_| match count.fetch_add(1, Ordering::SeqCst) {
            0 => LoopbackAnswer::Reply(reply("200 OK", body.as_bytes())),
            _ => LoopbackAnswer::Reply(reply("200 OK", statuses.as_bytes())),
        });
        let client = client_in(
            "us-east-1",
            Https::plain(),
            &server.host(),
            Duration::from_secs(10),
            EC2.body_cap,
            held(),
            Manual::at(origin()),
        );
        let view = zoned(client, 3).volumes(ZONE);
        thread::sleep(Duration::from_millis(100));
        (view, server)
    };
    let plain = page("k");
    assert!(plain.len() > EC2.body_cap / 2 && plain.len() < EC2.body_cap);
    let (view, server) = read(plain);
    assert_eq!(view.map(|view| view.len()), Ok(per_page));
    assert_eq!(server.served.requests(), 2);
    let first = String::from_utf8(server.served.bodies()[0].clone()).unwrap();
    assert!(
        first.contains(&format!("&MaxResults={per_page}")),
        "{first}"
    );
    for character in ["&amp;", "\u{1D538}"] {
        let past = page(character);
        assert!(past.len() > EC2.body_cap, "{character}");
        let (view, server) = read(past);
        assert_eq!(view, Err(Unlisted), "{character}");
        assert_eq!(server.served.requests(), 1, "{character}");
    }
}

/// The view of one zone read whose volume page holds one row with the
/// elements `size` and `tags` written into it, and whose status page is
/// empty.
fn shaped(size: &str, tags: &str) -> Result<Vec<ListedVolume>, Unlisted> {
    let row = format!(
        "<item><volumeId>vol-00000000000000c01</volumeId>{size}<status>in-use</status><attachmentSet/>{tags}</item>"
    );
    let volumes = ok(&format!(
        "<DescribeVolumesResponse><volumeSet>{row}</volumeSet></DescribeVolumesResponse>"
    ));
    let statuses =
        ok("<DescribeVolumeStatusResponse><volumeStatusSet/></DescribeVolumeStatusResponse>");
    zone(vec![volumes, statuses], 1).0
}

fn tag(key: &str, value: &str) -> String {
    format!("<item><key>{key}</key><value>{value}</value></item>")
}

/// `ListedVolume::units` counts 4 KiB units, 262,144 for each GiB of
/// `size`, at 1 GiB, the least size the read takes, at the least and the
/// greatest `io2` size and at the widest number the read takes. `ListedVolume::layout` is the layout the row's
/// one `kestrike:layout` tag holds in the text a create writes, read
/// beside the row's other tags and with whitespace between the item's
/// fields. The row keeps its stated layout beside a readable `Name` item
/// with two `value` fields.
#[test]
fn a_row_lists_its_capacity_in_units_and_the_layout_its_tag_states() {
    let gib = 1_u64 << 18;
    for (size, units) in [
        ("1", gib),
        ("4", 4 * gib),
        ("500", 500 * gib),
        ("65536", 65_536 * gib),
        ("4294967295", 4_294_967_295 * gib),
    ] {
        let view = shaped(&format!("<size>{size}</size>"), "").unwrap();
        assert_eq!((view[0].units, view[0].layout), (units, None), "{size}");
    }
    let layout = Layout {
        units: 18_446_744_073_709_551_615,
        slots: 4_294_967_295,
        slot_units: 2,
        entries: 0,
    };
    let text = "18446744073709551615/4294967295/2/0";
    let stated = tag(LAYOUT_TAG, text);
    let indented =
        format!("\n  <item>\r\n\t<key>{LAYOUT_TAG}</key>\r\n\t<value>{text}</value>\n  </item>\n");
    let others = tag("kestrike:create-token", "t-1") + &tag("Name", "64/3/2/1");
    let twice = "<item><key>Name</key><value>x</value><value>y</value></item>";
    for tags in [
        stated.clone(),
        format!("{others}{stated}"),
        format!("{twice}{stated}"),
        indented,
    ] {
        let tags = format!("<tagSet>{tags}</tagSet>");
        let view = shaped("<size>500</size>", &tags).unwrap();
        assert_eq!(
            (view[0].units, view[0].layout),
            (GIB_500, Some(Some(layout))),
            "{tags}"
        );
    }
}

/// The zone is `Unlisted` for each `size` outside the plain decimal
/// numbers 1 to 4,294,967,295: an absent, empty, repeated or nested
/// element, zero, a sign, a leading zero, padding, another notation and
/// 4,294,967,296. The control row with `500` lists.
#[test]
fn a_size_outside_the_plain_numbers_of_gibibytes_leaves_the_zone_unlisted() {
    let sizes = [
        "",
        "<size/>",
        "<size>500</size><size>500</size>",
        "<size><gib>500</gib></size>",
        "<size>0</size>",
        "<size>+500</size>",
        "<size>-500</size>",
        "<size>0500</size>",
        "<size> 500</size>",
        "<size>500 </size>",
        "<size>5e2</size>",
        "<size>500.0</size>",
        "<size>0x1f4</size>",
        "<size>4294967296</size>",
    ];
    for size in sizes {
        assert_eq!(shaped(size, ""), Err(Unlisted), "{size}");
    }
    assert!(shaped("<size>500</size>", "").is_ok(), "the control row");
}

/// A row lists with its capacity and no stated layout in each of these
/// forms. An absent `tagSet`, an empty one and items under other keys
/// alone hold no layout tag, so the row lists as one that no create made
/// (`None`). A create can have made the volume of every other form, which
/// lists with a tag that states no layout (`Some(None)`): two items under
/// `kestrike:layout`, an item whose value is
/// absent or nested, and a value other than the text a create writes for
/// a layout (three or five fields, a sign, a leading zero, padding,
/// letters, an empty field, a field one past its width, another
/// separator). The control row with one item of that text states its
/// layout. A readable layout item with zero or two `value` fields, of
/// equal or differing text, gives its row the reading `Some(None)`,
/// also beside a readable layout item or an item whose `key` holds
/// `<k>Name</k>`: the zone is `Unlisted` where another copy of the volume
/// states a layout, and every copy lists with a tag that states no layout
/// beside copies that hold no such tag and where every copy holds that
/// item.
#[test]
fn a_row_states_a_layout_only_through_one_tag_in_the_written_text() {
    let key = LAYOUT_TAG;
    let values = [
        "",
        "64/3/2",
        "64/3/2/1/0",
        "+64/3/2/1",
        "064/3/2/1",
        " 64/3/2/1",
        "64/3/2/1 ",
        "64/3/2/-1",
        "64//2/1",
        "a/b/c/d",
        "18446744073709551616/3/2/1",
        "64/4294967296/2/1",
        "64-3-2-1",
    ];
    let other = tag("kestrike:create-token", "64/3/2/1");
    let cased = tag("Kestrike:layout", "64/3/2/1");
    let padded = [" kestrike:layout", "kestrike:layout "].map(|key| tag(key, "64/3/2/1"));
    let (first, second) = (tag(key, "64/3/2/1"), tag(key, "65/3/2/1"));
    let repeated =
        format!("<item><key>{key}</key><value>64/3/2/1</value><value>64/3/2/2</value></item>");
    let equal =
        format!("<item><key>{key}</key><value>64/3/2/1</value><value>64/3/2/1</value></item>");
    let valueless = format!("<item><key>{key}</key></item>");
    let untagged = [
        String::new(),
        "<tagSet/>".to_owned(),
        format!("<tagSet>{other}</tagSet>"),
        format!("<tagSet>{cased}</tagSet>"),
        format!("<tagSet>{}</tagSet>", padded[0]),
        format!("<tagSet>{}</tagSet>", padded[1]),
    ];
    let mut tagged = vec![
        format!("<tagSet>{first}{first}</tagSet>"),
        format!("<tagSet>{first}{second}</tagSet>"),
        format!("<tagSet>{valueless}</tagSet>"),
        format!("<tagSet>{repeated}</tagSet>"),
        format!("<tagSet>{equal}</tagSet>"),
        format!("<tagSet><item><key>{key}</key><value><v>64/3/2/1</v></value></item></tagSet>"),
    ];
    let valued = values.iter().map(|value| tag(key, value));
    tagged.extend(valued.map(|item| format!("<tagSet>{item}</tagSet>")));
    for (sets, layout) in [(&untagged[..], None), (&tagged[..], Some(None))] {
        for tags in sets {
            let view = shaped("<size>500</size>", tags).unwrap();
            let row = (view[0].units, view[0].layout);
            assert_eq!(row, (GIB_500, layout), "{tags}");
        }
    }
    let view = shaped("<size>500</size>", &format!("<tagSet>{first}</tagSet>")).unwrap();
    assert_eq!(view[0].layout, Some(Some(STATED)), "the control row");
    let pages = zone_bodies();
    let unkeyed = "<item><key><k>Name</k></key><value>x</value></item>";
    let paired = [format!("{repeated}{first}"), format!("{first}{valueless}")];
    for none in [&repeated, &equal, &valueless, &paired[0], &paired[1]] {
        let beside = format!("{none}{unkeyed}");
        for row in [none, &beside] {
            for (copies, requests) in [([&first, row, &first], 2), ([&first, &first, row], 3)] {
                let copies = copies.map(String::as_str);
                assert_eq!(copied(&pages, copies), unlisted(requests), "{copies:?}");
            }
            let among = copied(&pages, ["", row.as_str(), ""]);
            assert_eq!(among, unstated(), "{row} among copies that state none");
            let every = copied(&pages, [row.as_str(); 3]);
            assert_eq!(every, unstated(), "{row} in every copy");
        }
    }
}

/// The zone is `Unlisted` for a `tagSet` that holds text, one that holds
/// an element other than `item`, and a repeated one.
#[test]
fn a_tag_set_of_another_shape_leaves_the_zone_unlisted() {
    let stated = tag(LAYOUT_TAG, "64/3/2/1");
    for tags in [
        format!("<tagSet>text{stated}</tagSet>"),
        format!("<tagSet><tag>{stated}</tag></tagSet>"),
        format!("<tagSet>{stated}</tagSet><tagSet>{stated}</tagSet>"),
    ] {
        assert_eq!(shaped("<size>500</size>", &tags), Err(Unlisted), "{tags}");
    }
}

/// Two rows of one volume ID agree on capacity and stated layout, or the
/// zone is `Unlisted` after the page that holds the second row.
#[test]
fn a_repeated_row_with_another_capacity_or_stated_layout_is_unlisted() {
    let id = "vol-00000000000000a01";
    let row = volume_row(id, "in-use", &["i-0000000000000a001"]);
    let resized = row.replacen("<size>500</size>", "<size>501</size>", 1);
    let tags = format!("<tagSet>{}</tagSet>", tag(LAYOUT_TAG, "64/3/2/1"));
    let retagged = row.replacen("<size>500</size>", &format!("<size>500</size>{tags}"), 1);
    for repeat in [&resized, &retagged] {
        assert_ne!(*repeat, row);
        let (view, replay) = zone(with_third_page_row(repeat), 3);
        assert_eq!(view, Err(Unlisted), "{repeat}");
        assert_eq!(replay.sent().len(), 3);
    }
    assert_eq!(zone(with_third_page_row(&row), 3).0.unwrap().len(), 7);
    let tagged = |layout: &str| {
        let tags = format!("<tagSet>{}</tagSet>", tag(LAYOUT_TAG, layout));
        let row = volume_row("vol-00000000000000d01", "in-use", &[]);
        row.replacen("<size>500</size>", &format!("<size>500</size>{tags}"), 1)
    };
    let paged = |second: &str| {
        let first = tagged("64/3/2/1");
        let volumes = ok(&format!(
            "<DescribeVolumesResponse><volumeSet>{first}{second}</volumeSet></DescribeVolumesResponse>"
        ));
        let statuses =
            ok("<DescribeVolumeStatusResponse><volumeStatusSet/></DescribeVolumeStatusResponse>");
        zone(vec![volumes, statuses], 1).0
    };
    for (other, layout) in APART {
        let tags = format!("<tagSet>{}</tagSet>", tag(LAYOUT_TAG, other));
        let view = shaped("<size>500</size>", &tags).unwrap();
        assert_eq!(view[0].layout, Some(Some(layout)), "{other}");
        assert_eq!(paged(&tagged(other)), Err(Unlisted), "{other}");
    }
    let same = paged(&tagged("64/3/2/1")).unwrap();
    assert_eq!((same.len(), same[0].layout), (2, same[1].layout));
    assert_eq!(same[0].layout, Some(Some(STATED)));
}

#[test]
fn a_repeated_row_with_an_unreadable_tag_item_in_one_copy_lists_with_no_stated_layout() {
    let stated = tag(LAYOUT_TAG, "64/3/2/1");
    let unread = "<item><key><k>Name</k></key><value>x</value></item>";
    let row = |id: &str, tags: &str| {
        let row = volume_row(id, "in-use", &[]);
        let tags = format!("<size>500</size><tagSet>{tags}</tagSet>");
        row.replacen("<size>500</size>", &tags, 1)
    };
    let (twice, other) = ("vol-00000000000000d01", "vol-00000000000000d02");
    let paged = |second: &str| {
        let rows = row(twice, &stated) + &row(other, &stated) + &row(twice, second);
        let volumes = ok(&format!(
            "<DescribeVolumesResponse><volumeSet>{rows}</volumeSet></DescribeVolumesResponse>"
        ));
        let statuses =
            ok("<DescribeVolumeStatusResponse><volumeStatusSet/></DescribeVolumeStatusResponse>");
        zone(vec![volumes, statuses], 1).0
    };
    let layouts = |view: Vec<ListedVolume>| {
        let layouts = view
            .iter()
            .map(|row| (row.volume.as_str().to_owned(), row.layout));
        layouts.collect::<Vec<_>>()
    };
    let layout = Some(Some(STATED));
    let same = layouts(paged(&stated).unwrap());
    let all = [twice, other, twice].map(|id| (id.to_owned(), layout));
    assert_eq!(same, all, "the control rows");
    let mixed = layouts(paged(&format!("{stated}{unread}")).unwrap());
    let kept = [(twice, Some(None)), (other, layout), (twice, Some(None))];
    assert_eq!(mixed, kept.map(|(id, layout)| (id.to_owned(), layout)));
    let retagged = paged(&tag(LAYOUT_TAG, "64/3/2/2"));
    assert_eq!(retagged, Err(Unlisted), "two readable copies that differ");
}

/// A volume lists the layout tag of its own rows alone. Of two volumes added
/// to the authored pages, one in good health and one impaired, one row holds
/// the tag: that volume lists with the layout it states and the other with
/// no tag, whichever of the two holds it and whichever row stands first.
#[test]
fn a_volume_beside_a_tagged_one_lists_with_no_tag_of_its_own() {
    let (sound, troubled) = ("vol-00000000000000d01", "vol-00000000000000d02");
    let tags = format!("<tagSet>{}</tagSet>", tag(LAYOUT_TAG, "64/3/2/1"));
    let statuses = status_row(sound, "ok") + &status_row(troubled, "impaired");
    for holder in [sound, troubled] {
        for order in [[sound, troubled], [troubled, sound]] {
            let rows = order.map(|id| {
                let own = if id == holder { tags.as_str() } else { "" };
                let size = format!("<size>500</size>{own}");
                volume_row(id, "available", &[]).replacen("<size>500</size>", &size, 1)
            });
            let mut bodies = zone_bodies();
            bodies[2] = prepended(&bodies[2], "volumeSet", &rows.concat());
            bodies[4] = prepended(&bodies[4], "volumeStatusSet", &statuses);
            let view = zone(answers(&bodies), 3).0.unwrap();
            let listed = [sound, troubled].map(|id| {
                let row = view.iter().find(|row| row.volume.as_str() == id);
                row.map(|row| (row.condition.status, row.layout)).unwrap()
            });
            let own = |id: &str| (id == holder).then_some(Some(STATED));
            let expected = [
                (VolumeStatus::Ok, own(sound)),
                (VolumeStatus::Impaired, own(troubled)),
            ];
            assert_eq!(listed, expected, "{holder} holds the tag, in {order:?}");
        }
    }
}

/// The ID of the three volume rows that `copied` builds.
const COPIED: &str = "vol-00000000000000d01";

/// The layout that the tag text `64/3/2/1` states.
const STATED: Layout = Layout {
    units: 64,
    slots: 3,
    slot_units: 2,
    entries: 1,
};

/// Tag texts of layouts that each differ from `64/3/2/1` in one field.
const APART: [(&str, Layout); 4] = [
    (
        "64/3/2/2",
        Layout {
            entries: 2,
            ..STATED
        },
    ),
    (
        "65/3/2/1",
        Layout {
            units: 65,
            ..STATED
        },
    ),
    ("64/4/2/1", Layout { slots: 4, ..STATED }),
    (
        "64/3/3/1",
        Layout {
            slot_units: 3,
            ..STATED
        },
    ),
];

type Copies = (Result<Vec<Option<Option<Layout>>>, Unlisted>, usize);

fn copied(pages: &[String], copies: [&str; 3]) -> [Copies; 2] {
    let row = |tags: &&str| {
        let row = volume_row(COPIED, "in-use", &[]);
        let tags = format!("<size>500</size><tagSet>{tags}</tagSet>");
        row.replacen("<size>500</size>", &tags, 1)
    };
    let rows: String = copies.iter().map(row).collect();
    let volumes = ok(&format!(
        "<DescribeVolumesResponse><volumeSet>{rows}</volumeSet></DescribeVolumesResponse>"
    ));
    let statuses =
        ok("<DescribeVolumeStatusResponse><volumeStatusSet/></DescribeVolumeStatusResponse>");
    let mut bodies = pages.to_vec();
    for (page, tags) in copies.iter().enumerate() {
        bodies[page] = prepended(&bodies[page], "volumeSet", &row(tags));
    }
    [(vec![volumes, statuses], 1), (answers(&bodies), 3)].map(|(answers, pages)| {
        let (view, replay) = zone(answers, pages);
        let own = |view: Vec<ListedVolume>| {
            let own = view.iter().filter(|row| row.volume.as_str() == COPIED);
            own.map(|row| row.layout).collect()
        };
        (view.map(own), replay.count())
    })
}

fn unlisted(requests: usize) -> [Copies; 2] {
    [(Err(Unlisted), 1), (Err(Unlisted), requests)]
}

fn unstated() -> [Copies; 2] {
    [(Ok(vec![Some(None); 3]), 2), (Ok(vec![Some(None); 3]), 5)]
}

/// Two readable copies of `COPIED` whose layouts differ in one field leave
/// the zone `Unlisted` beside a third copy with an unreadable item. Two
/// that agree list the volume with no stated layout beside `unread`.
#[test]
fn an_unread_copy_among_two_readable_copies_of_another_layout_leaves_the_zone_unlisted() {
    let first = tag(LAYOUT_TAG, "64/3/2/1");
    let bare = "<item><key><k>Name</k></key><value>x</value></item>".to_owned();
    let unread = format!("{first}{bare}");
    let pages = zone_bodies();
    for (other, _) in APART {
        let second = tag(LAYOUT_TAG, other);
        let differing = [
            ([&first, &unread, &second], 3),
            ([&unread, &first, &second], 3),
            ([&first, &second, &unread], 2),
            ([&second, &unread, &first], 2),
            ([&first, &bare, &second], 3),
            ([&second, &bare, &first], 3),
            ([&bare, &first, &second], 3),
            ([&bare, &second, &first], 3),
            ([&first, &second, &bare], 2),
            ([&second, &first, &bare], 2),
        ];
        for (order, requests) in differing {
            let copies = order.map(String::as_str);
            assert_eq!(copied(&pages, copies), unlisted(requests), "{copies:?}");
        }
    }
    let agreeing = [
        [&first, &unread, &first],
        [&unread, &first, &first],
        [&first, &first, &unread],
    ];
    for order in agreeing {
        let copies = order.map(String::as_str);
        assert_eq!(copied(&pages, copies), unstated(), "{copies:?}");
    }
}

/// A copy of `COPIED` with an unreadable item ends the read `Unlisted`
/// where its readable layout item differs from another copy's layout.
#[test]
fn a_copy_with_an_unreadable_item_conflicts_only_through_a_readable_layout_item() {
    let (first, second) = (tag(LAYOUT_TAG, "64/3/2/1"), tag(LAYOUT_TAG, "64/3/2/2"));
    let unlaid = tag("Name", "64/3/2/2");
    let short = tag(LAYOUT_TAG, "64/3/2");
    let twice = format!("{second}{second}");
    let hidden = [
        "<item><key><k>Name</k></key><value>x</value></item>".to_owned(),
        "<item><key>Name</key><key>Name</key><value>x</value></item>".to_owned(),
        format!("<item><key>Name</key><key>{LAYOUT_TAG}</key><value>64/3/2/1</value></item>"),
        format!("<item><key>{LAYOUT_TAG}</key><key>Name</key><value>64/3/2/1</value></item>"),
        "<item><value>x</value></item>".to_owned(),
        "<item><key/><value>x</value></item>".to_owned(),
        "<item><key>Name</key><value><v>x</v></value></item>".to_owned(),
        "<item><key>Name</key><tag><key>Name</key></tag><value>x</value></item>".to_owned(),
        "<item><key>Name</key><value>x</value>text</item>".to_owned(),
        format!("<item><key>{LAYOUT_TAG}<k/></key><value>64/3/2/2</value></item>"),
    ];
    let unread = [
        format!("<item><key>{LAYOUT_TAG}</key><value><v>64/3/2/1</v></value></item>"),
        format!("<item><key>{LAYOUT_TAG}</key><tag><v>x</v></tag><value>64/3/2/1</value></item>"),
        format!("<item>text<key>{LAYOUT_TAG}</key><value>64/3/2/1</value></item>"),
    ];
    let pages = zone_bodies();
    let placed = |copy: &str, others: &str| {
        [0, 1, 2].map(|at| {
            let mut copies = [others; 3];
            copies[at] = copy;
            copied(&pages, copies)
        })
    };
    let differs = |copy: &str, others: &str| {
        let stopped = [unlisted(2), unlisted(2), unlisted(3)];
        assert_eq!(placed(copy, others), stopped, "{copy} among {others}");
    };
    let agrees = |copy: &str, others: &str| {
        let listed = [unstated(), unstated(), unstated()];
        assert_eq!(placed(copy, others), listed, "{copy} among {others}");
    };
    for item in &hidden {
        let (ahead, behind) = (format!("{first}{item}"), format!("{item}{first}"));
        for (other, same) in [
            (format!("{second}{item}"), &ahead),
            (format!("{item}{second}"), &behind),
        ] {
            for others in [&first, same, &unlaid] {
                differs(&other, others);
            }
            agrees(same, &first);
        }
        agrees(&ahead, &behind);
        agrees(&behind, &ahead);
        for none in [
            format!("{item}{short}"),
            format!("{second}{item}{second}"),
            format!("{second}{short}{item}"),
        ] {
            differs(&none, &first);
            agrees(&none, &unlaid);
        }
        agrees(item, &first);
        for named in [format!("{item}{unlaid}"), format!("{unlaid}{item}")] {
            agrees(&named, &first);
            agrees(&named, &unlaid);
        }
    }
    for item in &unread {
        for none in [
            format!("{second}{item}"),
            format!("{item}{second}"),
            format!("{first}{item}"),
            format!("{item}{first}"),
        ] {
            differs(&none, &first);
            agrees(&none, &unlaid);
            agrees(&none, &twice);
        }
        agrees(item, &first);
        agrees(item, &second);
    }
    let (one, two) = (&unread[0], &unread[1]);
    for pair in [format!("{one}{two}"), format!("{two}{one}")] {
        agrees(&pair, &first);
        agrees(&pair, &second);
        let settled = format!("{pair}{first}");
        differs(&settled, &first);
        agrees(&settled, &unlaid);
    }
}

/// An item whose key is repeated or nested can hide a second layout tag,
/// so a row that holds one beside a well-formed `kestrike:layout` item
/// lists with its capacity and a tag that states no layout. The same layout
/// item beside items with one readable key each states its layout.
#[test]
fn an_item_with_an_unreadable_key_leaves_the_row_s_layout_unstated() {
    let stated = tag(LAYOUT_TAG, "64/3/2/1");
    let hidden = [
        format!("<item><key>Name</key><key>{LAYOUT_TAG}</key><value>65/3/2/1</value></item>"),
        format!("<item><key>{LAYOUT_TAG}</key><key>Name</key><value>65/3/2/1</value></item>"),
        format!("<item><key><k>{LAYOUT_TAG}</k></key><value>65/3/2/1</value></item>"),
        "<item><value>65/3/2/1</value></item>".to_owned(),
        "<item><key/><value>65/3/2/1</value></item>".to_owned(),
        format!("<item><key>Name</key><value><key>{LAYOUT_TAG}</key></value></item>"),
        format!(
            "<item><key>Name</key><tag><key>{LAYOUT_TAG}</key></tag><value>65/3/2/1</value></item>"
        ),
    ];
    for item in &hidden {
        for tags in [format!("{stated}{item}"), format!("{item}{stated}")] {
            let view = shaped("<size>500</size>", &format!("<tagSet>{tags}</tagSet>")).unwrap();
            let row = (view[0].units, view[0].layout);
            assert_eq!(row, (GIB_500, Some(None)), "{tags}");
        }
    }
    let readable = tag("Name", "65/3/2/1") + &stated;
    let view = shaped("<size>500</size>", &format!("<tagSet>{readable}</tagSet>")).unwrap();
    assert_eq!(view[0].layout, Some(Some(STATED)), "the control row");
}

/// A zone read that answers `answers` with at most `pages` pages, with the
/// sightings `VolumeSource::sighted` takes behind it and a second take.
fn zone_sighted(answers: Vec<Answer>, pages: u16) -> SightedRead {
    let replay = Replay::new(answers);
    let client = client(replay.clone(), "fake", DEADLINE);
    let mut volumes = zoned(client, pages);
    let listed = volumes.volumes(ZONE);
    let sighted = volumes.sighted();
    (listed, sighted, volumes.sighted())
}

type Sightings = Vec<(VolumeId, Vec<String>)>;

type SightedRead = (Result<Vec<ListedVolume>, Unlisted>, Sightings, Sightings);

/// A zone read that refuses its listing keeps, for `VolumeSource::sighted`,
/// the attachment entries of each row whose volume ID and attachment set it
/// read ahead of the refusal, whatever refuses it: a second row of the
/// volume with other entries, a second row that states another layout, a
/// later volume page that fails, a status page that fails and two differing
/// statuses of one volume. An `in-use` row with no attachment record sights
/// one empty entry. A whole listing keeps no sighting, and the take after a
/// first one returns none.
#[test]
fn a_refused_zone_listing_keeps_the_sightings_of_the_rows_it_read() {
    let id = "vol-0feedface0000001";
    let held = "i-0123456789abcdef0";
    let row = volume_row(id, "in-use", &[held]);
    let volume = VolumeId::new(id).unwrap();
    let seen = vec![(volume, vec![held.to_owned()])];
    let first_page = |extra: &str| {
        let mut bodies = zone_bodies();
        bodies[0] = prepended(&bodies[0], "volumeSet", &format!("{row}{extra}"));
        bodies
    };
    let whole = zone_sighted(answers(&first_page("")), 3);
    assert!(whole.0.is_ok(), "{:?}", whole.0);
    assert_eq!((whole.1, whole.2), (Vec::new(), Vec::new()));
    let moved = volume_row(id, "in-use", &["i-0fedcba9876543210"]);
    let tagged = |layout: &str| {
        let tags = format!("<tagSet>{}</tagSet>", tag(LAYOUT_TAG, layout));
        row.replacen("<attachmentSet>", &format!("{tags}<attachmentSet>"), 1)
    };
    let mut cases: Vec<(&str, Vec<String>, Sightings)> = vec![(
        "a second row with other entries",
        first_page(&moved),
        vec![
            seen[0].clone(),
            (volume, vec!["i-0fedcba9876543210".to_owned()]),
        ],
    )];
    let mut restated = zone_bodies();
    let both = format!("{}{}", tagged("64/3/2/1"), tagged("64/3/2/2"));
    restated[0] = prepended(&restated[0], "volumeSet", &both);
    cases.push((
        "a second row of another layout",
        restated,
        [seen.clone(), seen.clone()].concat(),
    ));
    let sightings = authored().into_iter().filter_map(|row| {
        let unread = row.attachments.is_empty() && row.condition.state == ListedVolumeState::InUse;
        match unread {
            true => Some((row.volume, vec![String::new()])),
            false => (!row.attachments.is_empty()).then_some((row.volume, row.attachments)),
        }
    });
    let every = [seen.clone(), sightings.collect()].concat();
    let mut statuses = first_page("");
    let twice = format!("{}{}", status_row(id, "ok"), status_row(id, "impaired"));
    statuses[3] = prepended(&statuses[3], "volumeStatusSet", &twice);
    cases.push(("two differing statuses", statuses, every.clone()));
    for (case, bodies, sighted) in cases {
        let (listed, taken, again) = zone_sighted(answers(&bodies), 3);
        assert_eq!(listed, Err(Unlisted), "{case}");
        assert_eq!(taken, sighted, "{case}");
        assert_eq!(again, Vec::new(), "{case}");
    }
    for failed in [1, 3] {
        let mut replies = answers(&first_page(""));
        replies[failed] = Answer::Reply(503, fixture("request-limit-exceeded.xml"));
        let (listed, taken, _) = zone_sighted(replies, 3);
        assert_eq!(listed, Err(Unlisted), "page {failed}");
        assert!(taken.starts_with(&seen), "page {failed}: {taken:?}");
        assert!(every.starts_with(&taken), "page {failed}: {taken:?}");
        assert_eq!(taken == every, failed == 3, "page {failed}: {taken:?}");
    }
    let empty = volume_row(id, "in-use", &[]);
    let mut bodies = zone_bodies();
    bodies[0] = prepended(&bodies[0], "volumeSet", &empty);
    let mut replies = answers(&bodies);
    replies[1] = Answer::Reply(503, fixture("request-limit-exceeded.xml"));
    let (listed, taken, _) = zone_sighted(replies, 3);
    assert_eq!(listed, Err(Unlisted));
    assert_eq!(taken.first(), Some(&(volume, vec![String::new()])));
}

#[test]
fn an_in_use_row_whose_attachment_set_does_not_decode_sights_one_empty_entry() {
    let id = "vol-0feedface0000001";
    let held = "i-0123456789abcdef0";
    let row = volume_row(id, "in-use", &[held]);
    let volume = VolumeId::new(id).unwrap();
    let start = row.find("<attachmentSet>").unwrap();
    let end = row.find("</attachmentSet>").unwrap() + "</attachmentSet>".len();
    let set = &row[start..end];
    let absent = row.replacen(set, "", 1);
    let repeated = row.replacen(set, &format!("{set}{set}"), 1);
    let foreign = row.replacen(set, "<attachmentSet><record/></attachmentSet>", 1);
    for (case, broken) in [
        ("absent", absent),
        ("repeated", repeated),
        ("foreign", foreign),
    ] {
        let mut bodies = zone_bodies();
        bodies[0] = prepended(&bodies[0], "volumeSet", &broken);
        let (listed, taken, _) = zone_sighted(answers(&bodies), 3);
        assert_eq!(listed, Err(Unlisted), "{case}");
        assert_eq!(taken, [(volume, vec![String::new()])], "{case}");
    }
    let stopped = volume_row(id, "available", &[held]);
    let unlisted = stopped.replacen(set, "", 1);
    let mut bodies = zone_bodies();
    bodies[0] = prepended(&bodies[0], "volumeSet", &unlisted);
    let (listed, taken, _) = zone_sighted(answers(&bodies), 3);
    assert_eq!(listed, Err(Unlisted));
    assert_eq!(taken, [], "a row of another state sights nothing");
}

/// The zone read of `answers` under a bound of `pages` pages gives `Unlisted`, and this is the refusal the
/// adapter holds behind it.
fn refused(answers: Vec<Answer>, pages: u16) -> Option<Refusal> {
    let mut volumes = zoned(client(Replay::new(answers), "fake", DEADLINE), pages);
    assert_eq!(volumes.volumes(ZONE), Err(Unlisted));
    volumes.refused().cloned()
}

/// A page of a status other than 200 is held with its action, its status and the EC2 error code of its body,
/// for the volume listing and for the status listing behind three whole volume pages.
#[test]
fn a_page_of_another_status_is_held_with_its_action_its_status_and_its_error_code() {
    let denied = Answer::Reply(403, fixture("unauthorized-operation.xml"));
    let refusal = refused(vec![denied], 3).unwrap();
    let expected = Refusal::Status {
        action: "DescribeVolumes",
        status: 403,
        code: Some("UnauthorizedOperation".to_owned()),
    };
    assert_eq!(refusal, expected);
    assert_eq!(
        refusal.to_string(),
        "DescribeVolumes answered HTTP 403 with the code UnauthorizedOperation"
    );
    let mut script = answers(&zone_bodies()[..3]);
    script.push(Answer::Reply(500, fixture("internal-error.xml")));
    let expected = Refusal::Status {
        action: "DescribeVolumeStatus",
        status: 500,
        code: Some("InternalError".to_owned()),
    };
    assert_eq!(refused(script, 3), Some(expected));
}

/// The held error code is at most 64 ASCII letters, digits and periods. A longer code, a code with a space, a
/// code with an escape character and a body that is no error document are each held with no code.
#[test]
fn an_error_code_is_held_only_as_64_letters_digits_and_periods() {
    let body =
        |code: &str| fixture("unauthorized-operation.xml").replace("UnauthorizedOperation", code);
    let uncoded = Refusal::Status {
        action: "DescribeVolumes",
        status: 403,
        code: None,
    };
    let refused_codes = [
        "Unauthorized&#10;Operation".to_owned(),
        "Unauthorized\u{9b}31mOperation".to_owned(),
        "A".repeat(65),
        "Unauthorized Operation".to_owned(),
        "Unauthorized\u{1b}[31m".to_owned(),
    ];
    for code in refused_codes {
        let refusal = refused(vec![Answer::Reply(403, body(&code))], 3).unwrap();
        assert_eq!(refusal, uncoded, "{code:?}");
        assert_eq!(
            refusal.to_string(),
            "DescribeVolumes answered HTTP 403 with no error code"
        );
    }
    let longest = "Client.A1".to_owned() + &"b".repeat(55);
    assert_eq!(longest.len(), 64);
    let kept = Refusal::Status {
        action: "DescribeVolumes",
        status: 403,
        code: Some(longest.clone()),
    };
    assert_eq!(
        refused(vec![Answer::Reply(403, body(&longest))], 3),
        Some(kept)
    );
    let plain = Answer::Reply(403, "bad gateway".to_owned());
    assert_eq!(refused(vec![plain], 3), Some(uncoded));
}

/// A lost call is held as its fault: the action, the stage the call reached and the wire's error kind.
#[test]
fn a_lost_call_is_held_as_its_fault() {
    let lost = Answer::Lost(LostAt::Connect, ErrorKind::ConnectionRefused);
    let Some(Refusal::Call(fault)) = refused(vec![lost], 3) else {
        panic!("a lost call is held as Refusal::Call");
    };
    assert_eq!(
        (fault.action, fault.stage, fault.kind),
        (
            "DescribeVolumes",
            Stage::Connect,
            ErrorKind::ConnectionRefused
        )
    );
    let mut script = answers(&zone_bodies()[..3]);
    script.push(Answer::Lost(LostAt::Exchange, ErrorKind::TimedOut));
    let Some(Refusal::Call(fault)) = refused(script, 3) else {
        panic!("a lost call is held as Refusal::Call");
    };
    assert_eq!(
        (fault.action, fault.stage, fault.kind),
        ("DescribeVolumeStatus", Stage::Exchange, ErrorKind::TimedOut)
    );
}

/// An HTTP 200 outside the read's shape is held with its action: a document of another action, a document with
/// no set of items, and a continuation token the read already followed.
#[test]
fn a_200_outside_the_reads_shape_is_held_with_its_action() {
    let unusable = Some(Refusal::Reply {
        action: "DescribeVolumes",
    });
    let other = ok("<DescribeInstancesResponse><volumeSet/></DescribeInstancesResponse>");
    assert_eq!(refused(vec![other], 3), unusable);
    let unset = fixture("describe-volumes-zone-1.xml").replace("volumeSet", "volumes");
    assert_eq!(refused(vec![ok(&unset)], 3), unusable);
    let repeated = |pages: u16| {
        let mut answers = zone_pages();
        let second = fixture("describe-volumes-zone-2.xml")
            .replace("eyJ2IjoyLCJjIjoiYTA0In0+/=", "eyJ2IjoyLCJjIjoiYTAyIn0+/=");
        answers[1] = ok(&second);
        refused(answers, pages)
    };
    assert_eq!(repeated(3), unusable);
    assert_eq!(repeated(2), unusable);
}

/// A page behind the page bound is held with its action and the bound, and the refusal's text names both.
#[test]
fn a_page_behind_the_bound_is_held_with_its_action_and_the_bound() {
    let refusal = refused(zone_pages(), 2).unwrap();
    let expected = Refusal::Pages {
        action: "DescribeVolumes",
        pages: 2,
    };
    assert_eq!(refusal, expected);
    assert_eq!(
        refusal.to_string(),
        "DescribeVolumes holds a further page behind the page bound of 2"
    );
}

/// A row the adapter refuses is held with its action, its place in reply order, counted from 1 across the
/// pages, and its volume ID: a row of an undocumented state, and a second row of a listed volume in another
/// state, each placed first on the third volume page behind the four rows of the first two.
#[test]
fn a_refused_row_is_held_with_its_action_and_its_place_in_reply_order() {
    let fifth = |id: &str| Refusal::Row {
        action: "DescribeVolumes",
        item: 5,
        id: Some(id.to_owned()),
    };
    for (id, state) in [
        ("vol-00000000000000b01", "migrating"),
        ("vol-00000000000000a02", "error"),
    ] {
        let row = volume_row(id, state, &[]);
        assert_eq!(refused(with_third_page_row(&row), 3), Some(fifth(id)));
    }
}

/// A refused row's line ends with the ID the row holds, behind the action and the place: of a volume row in an
/// undocumented state, of a volume row whose ID `VolumeId` refuses, and of a status row with no status. The ID is
/// outside text, so a line holds one of at most 64 ASCII letters, digits and hyphens. A longer one, one with a
/// period, a space, a line end, an escape character or a letter outside ASCII, an empty one, and a row with no ID
/// element or with two each leave the line with the action and the place alone, and so does a status row whose ID
/// holds a period.
#[test]
fn a_refused_row_s_line_names_its_id_only_as_64_letters_digits_and_hyphens() {
    let line = |answers: Vec<Answer>| refused(answers, 3).unwrap().to_string();
    let fifth = "item 5 of DescribeVolumes is a row the listing cannot read, or one that differs from an \
                 earlier row of its volume or instance";
    let named = |id: &str| format!("{fifth}; the row holds the ID {id}");
    let of = |id: &str| line(with_third_page_row(&volume_row(id, "migrating", &[])));
    let longest = "vol-".to_owned() + &"b".repeat(60);
    assert_eq!(longest.len(), 64);
    for id in ["vol-00000000000000b01", "VOL-b01", longest.as_str()] {
        assert_eq!(of(id), named(id));
    }
    let statusless = zone_page(
        4,
        "<status>insufficient-data</status>\n                <details>",
        "<details>",
    );
    assert_eq!(
        line(statusless),
        "item 4 of DescribeVolumeStatus is a row the listing cannot read, or one that differs from an \
         earlier row of its volume or instance; the row holds the ID vol-00000000000000a04"
    );
    let longer = format!("{longest}b");
    for id in [
        longer.as_str(),
        "vol-b01.2",
        "vol-b01 ",
        "vol-b01&#10;item",
        "vol-b01\u{9b}31m",
        "vol-b\u{f6}1",
        "",
    ] {
        assert_eq!(of(id), fifth, "{id:?}");
    }
    let row = volume_row("vol-00000000000000b01", "migrating", &[]);
    let element = "<volumeId>vol-00000000000000b01</volumeId>";
    for elements in [String::new(), element.repeat(2)] {
        let row = row.replacen(element, &elements, 1);
        assert_eq!(line(with_third_page_row(&row)), fifth, "{elements:?}");
    }
    let mut bodies = zone_bodies();
    let dotted = status_row("vol-b01.2", "ok");
    bodies[3] = prepended(&bodies[3], "volumeStatusSet", &dotted);
    assert_eq!(
        line(answers(&bodies)),
        "item 1 of DescribeVolumeStatus is a row the listing cannot read, or one that differs from an \
         earlier row of its volume or instance"
    );
}

/// The adapter holds a refusal from an `Unlisted` zone listing until its next zone listing starts: none before
/// the first listing, the first failure behind a denied page, and none behind a listing that read whole.
#[test]
fn a_listing_that_reads_whole_holds_no_refusal() {
    let mut script = vec![Answer::Reply(403, fixture("unauthorized-operation.xml"))];
    script.extend(zone_pages());
    let mut volumes = zoned(client(Replay::new(script), "fake", DEADLINE), 3);
    assert_eq!(volumes.refused(), None);
    assert_eq!(volumes.volumes(ZONE), Err(Unlisted));
    assert!(matches!(
        volumes.refused(),
        Some(Refusal::Status { status: 403, .. })
    ));
    assert_eq!(volumes.volumes(ZONE).unwrap(), authored());
    assert_eq!(volumes.refused(), None);
}

fn unwarmed(
    replay: &Replay,
    delay: Duration,
    deadline: Duration,
) -> (
    Volumes<Replay, Manual, ZoneListing>,
    crate::loopback::Server,
) {
    let metadata = slow_metadata([delay; 3]);
    let role = Role::at(metadata.address);
    let clock = Manual::at(origin());
    let client = client_in(
        "us-east-1",
        replay.clone(),
        "fake",
        deadline,
        1024 * 1024,
        role,
        clock,
    );
    (zoned(client, 3), metadata)
}

#[test]
fn a_listing_whose_first_call_ends_at_the_credential_wait_sends_its_page_once_more() {
    let replay = Replay::new(zone_pages());
    let (mut volumes, metadata) = unwarmed(&replay, Duration::from_millis(200), EC2.deadline);
    assert_eq!(volumes.volumes(ZONE).unwrap(), authored());
    assert_eq!(volumes.refused(), None);
    assert_eq!(replay.count(), 5);
    assert_eq!(metadata.served.requests(), 3);
}

#[test]
fn a_page_called_once_more_stays_under_the_listings_one_deadline() {
    let ms = Duration::from_millis;
    let replay = Replay::new([]);
    let (mut volumes, _metadata) = unwarmed(&replay, ms(400), ms(700));
    let start = Instant::now();
    assert_eq!(volumes.volumes(ZONE), Err(Unlisted));
    let elapsed = start.elapsed();
    let fault = match volumes.refused() {
        Some(Refusal::Call(fault)) => *fault,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        (fault.action, fault.stage, fault.kind),
        ("DescribeVolumes", Stage::Credentials, ErrorKind::TimedOut)
    );
    assert!(elapsed >= ms(700), "{elapsed:?}");
    assert!(elapsed < ms(950), "{elapsed:?}");
    assert_eq!(replay.count(), 0);
}

/// A read of a zone other than the listing's is held as `Refusal::Zone` and sends no request.
#[test]
fn a_read_of_another_zone_is_held_as_the_zone_refusal() {
    let replay = Replay::new([]);
    let mut volumes = zoned(client(replay.clone(), "fake", DEADLINE), 3);
    assert_eq!(volumes.volumes(Zone(2)), Err(Unlisted));
    assert_eq!(volumes.refused(), Some(&Refusal::Zone));
    assert_eq!(replay.count(), 0);
}

/// The zone's test stands behind a row's sighting, as each check that can
/// refuse the listing does. A listing refused for a volume row of another
/// zone keeps the sightings of the rows read ahead of that row and the
/// row's own, and none of a row behind it: the renamed row opens the
/// second volume page, as the row of the third volume, and the fourth
/// volume's row stands behind it. A listing refused for a status
/// row of another zone keeps the sightings of every volume row. The
/// authored rows that hold no attachment record are not in use and sight
/// nothing.
#[test]
fn a_listing_refused_for_a_row_of_another_zone_keeps_the_sightings_it_read() {
    let sighting = |volume: &str, instances: &[&str]| {
        let entries: Vec<String> = instances.iter().map(|id| (*id).to_owned()).collect();
        (VolumeId::new(volume).unwrap(), entries)
    };
    let third = ["i-0000000000000a003", "i-0000000000000a004"];
    let every = [
        sighting("vol-00000000000000a01", &["i-0000000000000a001"]),
        sighting("vol-00000000000000a03", &third),
        sighting("vol-00000000000000a04", &["i-0000000000000a005"]),
        sighting("vol-00000000000000a06", &["i-0000000000000a006"]),
    ];
    for (listing, at, kept) in [("volume", 1, 2), ("status", 3, 4)] {
        let bodies = one_row_of_another_zone(at);
        let (listed, taken, again) = zone_sighted(answers(&bodies), 3);
        assert_eq!(listed, Err(Unlisted), "{listing}");
        assert_eq!(taken, every[..kept], "{listing}");
        assert_eq!(again, Vec::new(), "{listing}");
    }
}

/// The replay records the deadline that the class gives its wire. The EC2 service deadline of 10 s stands for the
/// zone's class, and a host's class ends at 1 s, or earlier under a shorter service deadline.
#[test]
fn a_host_s_one_volume_listing_ends_within_the_takeover_s_bound_whatever_the_service_deadline() {
    let second = Duration::from_secs(1);
    let short = Duration::from_millis(200);
    let reply = || Replay::new([ok(&fixture("describe-volumes-attachments.xml"))]);
    let zoned = |wire| {
        let volumes = Volumes::new(client(wire, "fake", EC2.deadline)).unwrap();
        volumes.for_zone(listing(1)).unwrap()
    };
    let hosted = |wire, deadline| Volumes::new(client(wire, "fake", deadline)).unwrap();
    let rows = [(EC2.deadline, second), (second, second), (short, short)];
    assert_eq!(EC2.deadline, 10 * second);
    for (service, bound) in rows {
        let replay = reply();
        let start = Instant::now();
        assert!(
            hosted(replay.clone(), service)
                .attachments(&volume())
                .is_ok()
        );
        let end = Instant::now();
        let deadline = replay.sent()[0].deadline;
        assert!(
            start + bound <= deadline && deadline <= end + bound,
            "{service:?}"
        );
    }
    let replay = reply();
    let start = Instant::now();
    assert!(zoned(replay.clone()).attachments(&volume()).is_ok());
    assert!(replay.sent()[0].deadline >= start + EC2.deadline);
}
